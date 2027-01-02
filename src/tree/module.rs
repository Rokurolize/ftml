/*
 * tree/module.rs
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

use super::clone::{option_string_to_owned, string_to_owned};
use super::{AttributeMap, Element};
use serde::{Deserialize, Deserializer, Serialize, Serializer};
use std::borrow::Cow;
use std::num::NonZeroU32;
use strum_macros::IntoStaticStr;

#[derive(Serialize, Deserialize, Debug, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct RawModuleArgument<'t> {
    pub name: Cow<'t, str>,
    pub value: Cow<'t, str>,
}

/// Paragraph placement classification used before rendering.
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub enum HostFragmentPlacement {
    /// The node remains safe inside a paragraph.
    Inline,
    /// The node owns block placement and breaks paragraph grouping.
    Block,
}

/// A trusted caller-inserted render node that preserves source boundaries.
/// The host must recognize and authorize the source before constructing it.
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HostFragment<'t> {
    /// Host dispatch key for this fragment.
    pub name: Cow<'t, str>,
    /// Paragraph placement selected before rendering.
    pub placement: HostFragmentPlacement,
    /// Exact opener or inline literal.
    pub source: Cow<'t, str>,
    /// Ordered raw arguments; duplicate names are retained.
    pub arguments: Vec<RawModuleArgument<'t>>,
    /// Exact body literal, distinct from an absent body and an empty body.
    pub body: Option<Cow<'t, str>>,
    /// Exact closing literal, when present.
    pub closing_source: Option<Cow<'t, str>>,
    /// Parsed body elements used for nested rendering and host effects.
    pub children: Vec<Element<'t>>,
}

impl<'t> HostFragment<'t> {
    pub(crate) fn is_inline_placement(&self) -> bool {
        self.placement == HostFragmentPlacement::Inline
    }

    /// Creates a paragraph-safe fragment.
    pub fn inline(
        name: impl Into<Cow<'t, str>>,
        source: impl Into<Cow<'t, str>>,
    ) -> Self {
        Self::new(name, HostFragmentPlacement::Inline, source)
    }

    /// Creates a block fragment that breaks paragraph grouping.
    pub fn block(name: impl Into<Cow<'t, str>>, source: impl Into<Cow<'t, str>>) -> Self {
        Self::new(name, HostFragmentPlacement::Block, source)
    }

    /// Creates a fragment with an explicit paragraph placement and opener literal.
    pub fn new(
        name: impl Into<Cow<'t, str>>,
        placement: HostFragmentPlacement,
        source: impl Into<Cow<'t, str>>,
    ) -> Self {
        Self {
            name: name.into(),
            placement,
            source: source.into(),
            arguments: Vec::new(),
            body: None,
            closing_source: None,
            children: Vec::new(),
        }
    }

    /// Appends an ordered raw argument, retaining duplicate names.
    pub fn with_argument(
        mut self,
        name: impl Into<Cow<'t, str>>,
        value: impl Into<Cow<'t, str>>,
    ) -> Self {
        self.arguments.push(RawModuleArgument {
            name: name.into(),
            value: value.into(),
        });
        self
    }

    /// Replaces the ordered raw argument list without normalizing duplicates.
    pub fn with_arguments(mut self, arguments: Vec<RawModuleArgument<'t>>) -> Self {
        self.arguments = arguments;
        self
    }

    /// Stores an exact body literal; an empty body remains distinct from no body.
    pub fn with_body(mut self, body: impl Into<Cow<'t, str>>) -> Self {
        self.body = Some(body.into());
        self
    }

    /// Leaves the body literal absent.
    pub fn without_body(mut self) -> Self {
        self.body = None;
        self
    }

    /// Stores the exact closing literal.
    pub fn with_closing_source(
        mut self,
        closing_source: impl Into<Cow<'t, str>>,
    ) -> Self {
        self.closing_source = Some(closing_source.into());
        self
    }

    /// Supplies already parsed children for nested rendering and effects.
    pub fn with_children(mut self, children: Vec<Element<'t>>) -> Self {
        self.children = children;
        self
    }

    /// Boxes this fragment under the existing module element payload.
    pub fn into_element(self) -> Element<'t> {
        Element::Module(Box::new(Module::HostFragment(self)))
    }

    /// Copies this fragment and its child tree into owned storage.
    pub fn to_owned(&self) -> HostFragment<'static> {
        HostFragment {
            name: string_to_owned(&self.name),
            placement: self.placement,
            source: string_to_owned(&self.source),
            arguments: self
                .arguments
                .iter()
                .map(RawModuleArgument::to_owned)
                .collect(),
            body: self.body.as_ref().map(|body| string_to_owned(body)),
            closing_source: self
                .closing_source
                .as_ref()
                .map(|source| string_to_owned(source)),
            children: self.children.iter().map(Element::to_owned).collect(),
        }
    }
}

impl RawModuleArgument<'_> {
    pub fn to_owned(&self) -> RawModuleArgument<'static> {
        RawModuleArgument {
            name: string_to_owned(&self.name),
            value: string_to_owned(&self.value),
        }
    }
}

#[derive(IntoStaticStr, Debug, Clone, PartialEq, Eq)]
pub enum Module<'t> {
    /// Lists all the backlinks on the given page.
    ///
    /// If no page is listed, the backlinks are returned for the current page.
    Backlinks {
        page: Option<Cow<'t, str>>,
    },

    Categories {
        include_hidden: bool,
    },

    Css {
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
        is_scss: bool,
    },

    Join {
        button_text: Option<Cow<'t, str>>,
        attributes: AttributeMap<'t>,
    },

    /// A delayed ListPages module invocation.
    ///
    /// FTML preserves the raw arguments and body. Runtime execution belongs to
    /// the application layer, where page queries and permissions are available.
    ListPages {
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
        /// Authored tail consumed by recovery of a malformed Wikidot head.
        legacy_tail: Cow<'t, str>,
    },

    CountPages {
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
    },

    /// A body-bearing module whose execution belongs to the application layer.
    ///
    /// FTML preserves the authored name, ordered arguments, and body without
    /// asserting that the runtime recognizes or authorizes the invocation.
    Runtime {
        name: Cow<'t, str>,
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
    },

    /// A caller-inserted host fragment that is never created by parsing or deserialization.
    HostFragment(HostFragment<'t>),

    /// Lists the structure of pages as connected by parenthood.
    ///
    /// Shows the hierarchy of parent relationships present on the given page.
    /// If no root page is listed, the tree returned is for the current page.
    PageTree {
        root: Option<Cow<'t, str>>,
        show_root: bool,
        depth: Option<NonZeroU32>,
    },

    Rate {
        arguments: Vec<RawModuleArgument<'t>>,
        body: Option<Cow<'t, str>>,
    },

    /// Redirects the browser to another page or URL.
    ///
    /// The destination is preserved verbatim. HTTP redirection, trailing-slash
    /// mapping, and the no-redirect notice belong to the application layer,
    /// which has the request URL and viewer context.
    Redirect {
        destination: Option<Cow<'t, str>>,
    },

    /// A delayed TagCloud module invocation.
    ///
    /// FTML preserves the raw arguments in source order, including duplicate
    /// names, empty values, and unknown names. Tag selection, limits, style
    /// interpolation, link building, and the legacy 3D wrapper belong to the
    /// application layer, where the site's tags are available.
    TagCloud {
        arguments: Vec<RawModuleArgument<'t>>,
    },
}

#[derive(Serialize)]
#[serde(rename_all = "kebab-case", tag = "module", content = "data")]
enum ModuleSer<'a, 't> {
    Backlinks {
        page: &'a Option<Cow<'t, str>>,
    },
    #[serde(rename_all = "kebab-case")]
    Categories {
        include_hidden: bool,
    },
    Css {
        arguments: &'a [RawModuleArgument<'t>],
        body: &'a Cow<'t, str>,
        is_scss: bool,
    },
    #[serde(rename_all = "kebab-case")]
    Join {
        button_text: &'a Option<Cow<'t, str>>,
        attributes: &'a AttributeMap<'t>,
    },
    ListPages {
        arguments: &'a [RawModuleArgument<'t>],
        body: &'a Cow<'t, str>,
        #[serde(skip_serializing_if = "str::is_empty")]
        legacy_tail: &'a Cow<'t, str>,
    },
    CountPages {
        arguments: &'a [RawModuleArgument<'t>],
        body: &'a Cow<'t, str>,
    },
    Runtime {
        name: &'a Cow<'t, str>,
        arguments: &'a [RawModuleArgument<'t>],
        body: &'a Cow<'t, str>,
    },
    #[serde(rename_all = "kebab-case")]
    PageTree {
        root: &'a Option<Cow<'t, str>>,
        show_root: bool,
        depth: Option<NonZeroU32>,
    },
    #[serde(rename = "rate")]
    RateEmpty,
    #[serde(rename = "rate")]
    Rate {
        #[serde(skip_serializing_if = "<[_]>::is_empty")]
        arguments: &'a [RawModuleArgument<'t>],
        #[serde(skip_serializing_if = "Option::is_none")]
        body: &'a Option<Cow<'t, str>>,
    },
    #[serde(rename_all = "kebab-case")]
    Redirect {
        destination: &'a Option<Cow<'t, str>>,
    },
    TagCloud {
        arguments: &'a [RawModuleArgument<'t>],
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", tag = "module", content = "data")]
enum ModuleTaggedDe<'t> {
    Backlinks {
        page: Option<Cow<'t, str>>,
    },
    #[serde(rename_all = "kebab-case")]
    Categories {
        include_hidden: bool,
    },
    Css {
        #[serde(default)]
        arguments: Vec<RawModuleArgument<'t>>,
        #[serde(default)]
        body: Cow<'t, str>,
        #[serde(default)]
        is_scss: bool,
    },
    #[serde(rename_all = "kebab-case")]
    Join {
        button_text: Option<Cow<'t, str>>,
        attributes: AttributeMap<'t>,
    },
    ListPages {
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
        #[serde(default)]
        legacy_tail: Cow<'t, str>,
    },
    CountPages {
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
    },
    Runtime {
        name: Cow<'t, str>,
        arguments: Vec<RawModuleArgument<'t>>,
        body: Cow<'t, str>,
    },
    #[serde(rename_all = "kebab-case")]
    PageTree {
        root: Option<Cow<'t, str>>,
        show_root: bool,
        depth: Option<NonZeroU32>,
    },
    Rate {
        #[serde(default)]
        arguments: Vec<RawModuleArgument<'t>>,
        #[serde(default)]
        body: Option<Cow<'t, str>>,
    },
    #[serde(rename_all = "kebab-case")]
    Redirect {
        destination: Option<Cow<'t, str>>,
    },
    TagCloud {
        arguments: Vec<RawModuleArgument<'t>>,
    },
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case", tag = "module")]
enum ModuleRateUnitDe {
    Rate,
}

#[derive(Deserialize)]
#[serde(untagged)]
enum ModuleDe<'t> {
    Tagged(ModuleTaggedDe<'t>),
    RateUnit(ModuleRateUnitDe),
}

impl Serialize for Module<'_> {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        let proxy = match self {
            Module::Backlinks { page } => ModuleSer::Backlinks { page },
            Module::Categories { include_hidden } => ModuleSer::Categories {
                include_hidden: *include_hidden,
            },
            Module::Css {
                arguments,
                body,
                is_scss,
            } => ModuleSer::Css {
                arguments,
                body,
                is_scss: *is_scss,
            },
            Module::Join {
                button_text,
                attributes,
            } => ModuleSer::Join {
                button_text,
                attributes,
            },
            Module::ListPages {
                arguments,
                body,
                legacy_tail,
            } => ModuleSer::ListPages {
                arguments,
                body,
                legacy_tail,
            },
            Module::CountPages { arguments, body } => {
                ModuleSer::CountPages { arguments, body }
            }
            Module::Runtime {
                name,
                arguments,
                body,
            } => ModuleSer::Runtime {
                name,
                arguments,
                body,
            },
            Module::HostFragment(_) => {
                return Err(serde::ser::Error::custom(
                    "host fragments cannot be serialized",
                ));
            }
            Module::PageTree {
                root,
                show_root,
                depth,
            } => ModuleSer::PageTree {
                root,
                show_root: *show_root,
                depth: *depth,
            },
            Module::Rate { arguments, body }
                if arguments.is_empty() && body.is_none() =>
            {
                ModuleSer::RateEmpty
            }
            Module::Rate { arguments, body } => ModuleSer::Rate { arguments, body },
            Module::Redirect { destination } => ModuleSer::Redirect { destination },
            Module::TagCloud { arguments } => ModuleSer::TagCloud { arguments },
        };
        proxy.serialize(serializer)
    }
}

impl<'de, 't> Deserialize<'de> for Module<'t> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        match ModuleDe::deserialize(deserializer)? {
            ModuleDe::Tagged(ModuleTaggedDe::Backlinks { page }) => {
                Ok(Module::Backlinks { page })
            }
            ModuleDe::Tagged(ModuleTaggedDe::Categories { include_hidden }) => {
                Ok(Module::Categories { include_hidden })
            }
            ModuleDe::Tagged(ModuleTaggedDe::Css {
                arguments,
                body,
                is_scss,
            }) => Ok(Module::Css {
                arguments,
                body,
                is_scss,
            }),
            ModuleDe::Tagged(ModuleTaggedDe::Join {
                button_text,
                attributes,
            }) => Ok(Module::Join {
                button_text,
                attributes,
            }),
            ModuleDe::Tagged(ModuleTaggedDe::ListPages {
                arguments,
                body,
                legacy_tail,
            }) => Ok(Module::ListPages {
                arguments,
                body,
                legacy_tail,
            }),
            ModuleDe::Tagged(ModuleTaggedDe::CountPages { arguments, body }) => {
                Ok(Module::CountPages { arguments, body })
            }
            ModuleDe::Tagged(ModuleTaggedDe::Runtime {
                name,
                arguments,
                body,
            }) => Ok(Module::Runtime {
                name,
                arguments,
                body,
            }),
            ModuleDe::Tagged(ModuleTaggedDe::PageTree {
                root,
                show_root,
                depth,
            }) => Ok(Module::PageTree {
                root,
                show_root,
                depth,
            }),
            ModuleDe::Tagged(ModuleTaggedDe::Rate { arguments, body }) => {
                Ok(Module::Rate { arguments, body })
            }
            ModuleDe::Tagged(ModuleTaggedDe::Redirect { destination }) => {
                Ok(Module::Redirect { destination })
            }
            ModuleDe::Tagged(ModuleTaggedDe::TagCloud { arguments }) => {
                Ok(Module::TagCloud { arguments })
            }
            ModuleDe::RateUnit(ModuleRateUnitDe::Rate) => Ok(Module::rate()),
        }
    }
}

/// Standard Wikidot modules that are evaluated at runtime by the application
/// layer rather than having dedicated parser rules in `MODULE_RULES`.
///
/// Live-verified against `sandbox-for-codex.wikidot.com`
/// (`ftml-m2-modules-20261208-105513-16386831`, rev 0) and Wikidot's standard
/// module set.
const WIKIDOT_STANDARD_RUNTIME_MODULES: &[&str] = &[
    "AdSenseUnit",
    "ChildPages",
    "BanSearch",
    "Clone",
    "Comments",
    "CurrencyConvert",
    "CreateAccount",
    "CountPages",
    "DeleteAccount",
    "Feed",
    "Files",
    "FrontSpecialMini",
    "ForumCategory",
    "ForumMiniActiveThreads",
    "ForumMiniRecentPosts",
    "ForumMiniRecentThreads",
    "ForumNewThread",
    "ForumStart",
    "ForumThread",
    "FrontForum",
    "ListDrafts",
    "ListUsers",
    "LoggedOut",
    "MailForm",
    "ManageSite",
    "Members",
    "MembershipApply",
    "MembershipByPassword",
    "MiniActiveThreads",
    "MiniRecentPosts",
    "MiniRecentThreads",
    "NewPage",
    "NewSite",
    "NextPage",
    "OrphanedPages",
    "PageCalendar",
    "Pages",
    "PagesByTag",
    "PreviousPage",
    "PreviousPages",
    "RatedPages",
    "RecentPosts",
    "RecentThreads",
    "Search",
    "SearchAll",
    "SearchUsers",
    "SendInvitations",
    "SiteChanges",
    "SiteGrid",
    "SitesTagCloud",
    "ThemePreviewer",
    "UserInfo",
    "WantedPages",
    "Watchers",
    "WhoInvited",
];

impl<'t> Module<'t> {
    pub(crate) fn is_inline_host_fragment(&self) -> bool {
        matches!(self, Module::HostFragment(fragment) if fragment.is_inline_placement())
    }

    /// Wraps a trusted host fragment in the module variant used by the renderers.
    pub fn host_fragment(fragment: HostFragment<'t>) -> Self {
        Self::HostFragment(fragment)
    }

    #[inline]
    pub const fn rate() -> Self {
        Self::Rate {
            arguments: Vec::new(),
            body: None,
        }
    }

    #[inline]
    pub fn name(&self) -> &'static str {
        self.into()
    }

    /// Returns `true` if `name` matches a standard Wikidot runtime module
    /// (case-insensitive ASCII).
    #[inline]
    pub fn is_wikidot_standard_runtime_name(name: &str) -> bool {
        WIKIDOT_STANDARD_RUNTIME_MODULES
            .iter()
            .any(|known| known.eq_ignore_ascii_case(name))
    }

    pub fn to_owned(&self) -> Module<'static> {
        match self {
            Module::Backlinks { page } => Module::Backlinks {
                page: option_string_to_owned(page),
            },
            Module::Categories { include_hidden } => Module::Categories {
                include_hidden: *include_hidden,
            },
            Module::Css {
                arguments,
                body,
                is_scss,
            } => Module::Css {
                arguments: arguments.iter().map(RawModuleArgument::to_owned).collect(),
                body: string_to_owned(body),
                is_scss: *is_scss,
            },
            Module::Join {
                button_text,
                attributes,
            } => Module::Join {
                button_text: option_string_to_owned(button_text),
                attributes: attributes.to_owned(),
            },
            Module::ListPages {
                arguments,
                body,
                legacy_tail,
            } => Module::ListPages {
                arguments: arguments.iter().map(RawModuleArgument::to_owned).collect(),
                body: string_to_owned(body),
                legacy_tail: string_to_owned(legacy_tail),
            },
            Module::CountPages { arguments, body } => Module::CountPages {
                arguments: arguments.iter().map(RawModuleArgument::to_owned).collect(),
                body: string_to_owned(body),
            },
            Module::Runtime {
                name,
                arguments,
                body,
            } => Module::Runtime {
                name: string_to_owned(name),
                arguments: arguments.iter().map(RawModuleArgument::to_owned).collect(),
                body: string_to_owned(body),
            },
            Module::HostFragment(fragment) => Module::HostFragment(fragment.to_owned()),
            Module::PageTree {
                root,
                show_root,
                depth,
            } => Module::PageTree {
                root: option_string_to_owned(root),
                show_root: *show_root,
                depth: *depth,
            },
            Module::Rate { arguments, body } => Module::Rate {
                arguments: arguments.iter().map(RawModuleArgument::to_owned).collect(),
                body: option_string_to_owned(body),
            },
            Module::Redirect { destination } => Module::Redirect {
                destination: option_string_to_owned(destination),
            },
            Module::TagCloud { arguments } => Module::TagCloud {
                arguments: arguments.iter().map(RawModuleArgument::to_owned).collect(),
            },
        }
    }
}

#[cfg(test)]
mod host_fragment_tests {
    use super::*;

    #[test]
    fn host_fragment_builder_preserves_source_arguments_body_and_children() {
        let fragment = HostFragment::block("figure", "[[figure align='center']]")
            .with_arguments(vec![RawModuleArgument {
                name: Cow::Borrowed("class"),
                value: Cow::Borrowed("wide"),
            }])
            .with_argument("class", "featured")
            .with_body("caption: 漢字 😀")
            .with_closing_source("[[/figure]]")
            .with_children(vec![Element::Text(Cow::Borrowed("inside"))]);

        assert_eq!(fragment.name, "figure");
        assert_eq!(fragment.placement, HostFragmentPlacement::Block);
        assert_eq!(fragment.source, "[[figure align='center']]");
        assert_eq!(fragment.arguments.len(), 2);
        assert_eq!(fragment.arguments[0].name, "class");
        assert_eq!(fragment.arguments[0].value, "wide");
        assert_eq!(fragment.arguments[1].value, "featured");
        assert_eq!(fragment.body.as_deref(), Some("caption: 漢字 😀"));
        assert_eq!(fragment.closing_source.as_deref(), Some("[[/figure]]"));
        assert_eq!(fragment.children, [Element::Text(Cow::Borrowed("inside"))]);

        let module = Module::host_fragment(fragment.clone());
        assert!(matches!(module, Module::HostFragment(_)));
        assert_eq!(module.to_owned(), module);
        let block_element = fragment.clone().into_element();
        assert!(matches!(block_element, Element::Module(_)));
        assert!(!block_element.paragraph_safe());
    }

    #[test]
    fn host_fragments_are_not_serializable_or_deserializable() {
        let fragment = HostFragment::inline("timer", "[[timer target=2030]]");
        let module = Module::host_fragment(fragment);

        assert!(serde_json::to_string(&module).is_err());
        assert!(
            serde_json::from_str::<Module<'static>>(
                r#"{"module":"host-fragment","data":{"name":"timer"}}"#
            )
            .is_err()
        );
    }

    #[test]
    fn host_fragment_without_body_keeps_body_absent() {
        let fragment = HostFragment::inline("footnote-ref", "[[footnote 1]]")
            .with_body("discarded")
            .without_body();
        let empty_body =
            HostFragment::inline("figure-caption", "[[figure]]").with_body("");

        assert_eq!(fragment.placement, HostFragmentPlacement::Inline);
        assert_eq!(fragment.body, None);
        assert_eq!(fragment.closing_source, None);
        assert!(fragment.children.is_empty());
        assert_eq!(empty_body.body.as_deref(), Some(""));
        assert_eq!(fragment.to_owned().body, None);
        assert_eq!(fragment.to_owned().closing_source, None);
        assert!(fragment.into_element().paragraph_safe());
    }

    #[test]
    fn host_fragment_types_are_send_and_sync() {
        fn assert_send_sync<T: Send + Sync>() {}

        assert_send_sync::<HostFragment<'static>>();
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn module_serde_preserves_legacy_rate_and_round_trips_all_variants() {
        let legacy_rate: Module<'static> =
            serde_json::from_str(r#"{"module":"rate"}"#).unwrap();
        assert_eq!(legacy_rate, Module::rate());
        assert_eq!(legacy_rate.name(), "Rate");
        assert_eq!(
            serde_json::to_value(&legacy_rate).unwrap(),
            serde_json::json!({"module": "rate"}),
        );

        let empty_data_rate: Module<'static> =
            serde_json::from_str(r#"{"module":"rate","data":{}}"#).unwrap();
        assert_eq!(empty_data_rate, Module::rate());

        let rich_rate = Module::Rate {
            arguments: vec![RawModuleArgument {
                name: Cow::Borrowed("mode"),
                value: Cow::Borrowed("stars"),
            }],
            body: Some(Cow::Borrowed("* star")),
        };
        let rich_json = serde_json::to_value(&rich_rate).unwrap();
        assert_eq!(
            rich_json,
            serde_json::json!({
                "module": "rate",
                "data": {
                    "arguments": [{"name": "mode", "value": "stars"}],
                    "body": "* star",
                }
            }),
        );
        let decoded: Module<'static> = serde_json::from_value(rich_json).unwrap();
        assert_eq!(decoded, rich_rate.to_owned());

        let variants = [
            Module::Backlinks {
                page: Some(Cow::Borrowed("p")),
            },
            Module::Categories {
                include_hidden: true,
            },
            Module::Css {
                arguments: vec![RawModuleArgument {
                    name: Cow::Borrowed("show"),
                    value: Cow::Borrowed("true"),
                }],
                body: Cow::Borrowed(".x { color: red; }"),
                is_scss: true,
            },
            Module::Join {
                button_text: Some(Cow::Borrowed("Join")),
                attributes: AttributeMap::new(),
            },
            Module::ListPages {
                arguments: vec![RawModuleArgument {
                    name: Cow::Borrowed("limit"),
                    value: Cow::Borrowed("1"),
                }],
                body: Cow::Borrowed("%%title%%"),
                legacy_tail: Cow::Borrowed(" tail"),
            },
            Module::CountPages {
                arguments: vec![RawModuleArgument {
                    name: Cow::Borrowed("category"),
                    value: Cow::Borrowed("*"),
                }],
                body: Cow::Borrowed("%%total%%"),
            },
            Module::Runtime {
                name: Cow::Borrowed("CountPages"),
                arguments: Vec::new(),
                body: Cow::Borrowed("%%total%%"),
            },
            Module::PageTree {
                root: Some(Cow::Borrowed("start")),
                show_root: true,
                depth: NonZeroU32::new(2),
            },
            Module::Redirect {
                destination: Some(Cow::Borrowed("other")),
            },
            Module::TagCloud {
                arguments: vec![RawModuleArgument {
                    name: Cow::Borrowed("limit"),
                    value: Cow::Borrowed("10"),
                }],
            },
        ];

        for variant in variants {
            let encoded = serde_json::to_string(&variant).unwrap();
            let decoded: Module<'static> = serde_json::from_str(&encoded).unwrap();
            assert_eq!(decoded, variant.to_owned());
        }
    }

    #[test]
    fn wikidot_standard_runtime_modules_include_host_rendered_modules() {
        for name in [
            "ChildPages",
            "Clone",
            "CreateAccount",
            "CurrencyConvert",
            "DeleteAccount",
            "FrontSpecialMini",
            "PageCalendar",
            "NewPage",
            "NewSite",
            "RatedPages",
            "PagesByTag",
            "PreviousPages",
            "Members",
            "Watchers",
            "ThemePreviewer",
            "BanSearch",
            "LoggedOut",
            "RecentThreads",
            "SiteGrid",
            "SitesTagCloud",
            "ForumMiniRecentThreads",
            "ForumThread",
        ] {
            assert!(Module::is_wikidot_standard_runtime_name(name), "{name}");
        }
    }
}
