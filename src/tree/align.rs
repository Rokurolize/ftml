/*
 * tree/align.rs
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

use regex::Regex;
use std::convert::TryFrom;
use std::str::FromStr;

#[derive(Serialize, Deserialize, Debug, Copy, Clone, Hash, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub enum Alignment {
    Left,
    Right,
    Center,
    Justify,
}

impl Alignment {
    pub fn name(self) -> &'static str {
        match self {
            Alignment::Left => "left",
            Alignment::Right => "right",
            Alignment::Center => "center",
            Alignment::Justify => "justify",
        }
    }

    pub fn wd_html_style(self) -> &'static str {
        match self {
            Alignment::Left => "text-align: left;",
            Alignment::Right => "text-align: right;",
            Alignment::Center => "text-align: center;",
            Alignment::Justify => "text-align: justify;",
        }
    }

    pub fn wj_html_class(self) -> &'static str {
        match self {
            Alignment::Left => "wj-align-left",
            Alignment::Right => "wj-align-right",
            Alignment::Center => "wj-align-center",
            Alignment::Justify => "wj-align-justify",
        }
    }
}

impl TryFrom<&'_ str> for Alignment {
    type Error = ();

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        match value {
            "<" => Ok(Alignment::Left),
            ">" => Ok(Alignment::Right),
            "=" => Ok(Alignment::Center),
            "==" => Ok(Alignment::Justify),
            _ => Err(()),
        }
    }
}

impl FromStr for Alignment {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

#[derive(Serialize, Deserialize, Debug, Copy, Clone, PartialEq, Eq)]
#[serde(rename_all = "kebab-case")]
pub struct FloatAlignment {
    pub align: Alignment,
    pub float: bool,
    #[serde(default = "default_recognized", skip_serializing_if = "is_recognized")]
    pub recognized: bool,
}

fn default_recognized() -> bool {
    true
}

fn is_recognized(recognized: &bool) -> bool {
    *recognized
}

impl FloatAlignment {
    pub fn parse(name: &str) -> Option<Self> {
        use std::sync::LazyLock;

        static IMAGE_ALIGNMENT_REGEX: LazyLock<Regex> =
            LazyLock::new(|| Regex::new(r"^[fF]?([<=>])").unwrap());

        IMAGE_ALIGNMENT_REGEX
            .find(name)
            .and_then(|mtch| FloatAlignment::try_from(mtch.as_str()).ok())
    }

    pub fn wd_html_class(self) -> &'static str {
        match (self.align, self.float) {
            (Alignment::Left, false) => "alignleft",
            (Alignment::Right, false) => "alignright",
            (Alignment::Center, false) => "aligncenter",
            (Alignment::Left, true) => "floatleft",
            (Alignment::Right, true) => "floatright",
            (Alignment::Center, true) => "floatcenter",
            (Alignment::Justify, false) => "aligncenter",
            (Alignment::Justify, true) => "floatcenter",
        }
    }

    pub(crate) fn wikidot_image_container_class(self) -> std::borrow::Cow<'static, str> {
        if !self.recognized || (self.float && self.align == Alignment::Center) {
            std::borrow::Cow::Borrowed("image-container")
        } else {
            std::borrow::Cow::Owned(format!("image-container {}", self.wd_html_class()))
        }
    }

    pub fn wj_html_class(self) -> &'static str {
        match (self.align, self.float) {
            (align, false) => align.wj_html_class(),
            (Alignment::Left, true) => "wj-float-left",
            (Alignment::Center, true) => "wj-float-center",
            (Alignment::Right, true) => "wj-float-right",
            (Alignment::Justify, true) => "wj-float-justify",
        }
    }
}

impl TryFrom<&'_ str> for FloatAlignment {
    type Error = ();

    fn try_from(value: &str) -> Result<Self, Self::Error> {
        let (align, float, recognized) = match value {
            "=" => (Alignment::Center, false, true),
            "<" => (Alignment::Left, false, true),
            ">" => (Alignment::Right, false, true),
            "f<" => (Alignment::Left, true, true),
            "f=" => (Alignment::Center, true, true),
            "f>" => (Alignment::Right, true, true),
            "F<" => (Alignment::Left, true, false),
            "F=" => (Alignment::Center, true, false),
            "F>" => (Alignment::Right, true, false),
            _ => return Err(()),
        };

        Ok(FloatAlignment {
            align,
            float,
            recognized,
        })
    }
}

impl FromStr for FloatAlignment {
    type Err = ();

    fn from_str(value: &str) -> Result<Self, Self::Err> {
        Self::try_from(value)
    }
}

#[test]
fn image_alignment() {
    macro_rules! test {
        ($input:expr) => {
            test!($input => None)
        };

        ($input:expr, $align:expr, $float:expr) => {
            test!($input => Some(FloatAlignment {
                align: $align,
                float: $float,
                recognized: true,
            }))
        };

        ($input:expr, $align:expr, $float:expr, $recognized:expr) => {
            test!($input => Some(FloatAlignment {
                align: $align,
                float: $float,
                recognized: $recognized,
            }))
        };

        ($input:expr => $expected:expr) => {{
            let actual = FloatAlignment::parse($input);
            let expected = $expected;

            assert_eq!(
                actual, expected,
                "Actual image alignment result does not match expected",
            );
        }};
    }

    test!("");
    test!("image");

    test!("=image", Alignment::Center, false);
    test!(">image", Alignment::Right, false);
    test!("<image", Alignment::Left, false);
    test!("f>image", Alignment::Right, true);
    test!("f<image", Alignment::Left, true);
    test!("f=image", Alignment::Center, true);

    test!("=IMAGE", Alignment::Center, false);
    test!(">IMAGE", Alignment::Right, false);
    test!("<IMAGE", Alignment::Left, false);
    test!("f>IMAGE", Alignment::Right, true);
    test!("f<IMAGE", Alignment::Left, true);
    test!("f=IMAGE", Alignment::Center, true);

    test!("F>IMAGE", Alignment::Right, true, false);
    test!("F<IMAGE", Alignment::Left, true, false);
    test!("F=IMAGE", Alignment::Center, true, false);
}

#[test]
fn alignment_helpers_cover_all_variants() {
    let cases = [
        (
            Alignment::Left,
            "<",
            "left",
            "text-align: left;",
            "wj-align-left",
        ),
        (
            Alignment::Right,
            ">",
            "right",
            "text-align: right;",
            "wj-align-right",
        ),
        (
            Alignment::Center,
            "=",
            "center",
            "text-align: center;",
            "wj-align-center",
        ),
        (
            Alignment::Justify,
            "==",
            "justify",
            "text-align: justify;",
            "wj-align-justify",
        ),
    ];

    for (alignment, token, name, wd_style, wj_class) in cases {
        assert_eq!(alignment.name(), name);
        assert_eq!(alignment.wd_html_style(), wd_style);
        assert_eq!(alignment.wj_html_class(), wj_class);
        assert_eq!(Alignment::try_from(token), Ok(alignment));
    }

    assert_eq!(Alignment::try_from(""), Err(()));
    assert_eq!(Alignment::try_from("f<"), Err(()));
}

#[test]
fn float_alignment_helpers_cover_classes() {
    let cases = [
        (
            FloatAlignment::try_from("<").unwrap(),
            "alignleft",
            "wj-align-left",
        ),
        (
            FloatAlignment::try_from(">").unwrap(),
            "alignright",
            "wj-align-right",
        ),
        (
            FloatAlignment::try_from("=").unwrap(),
            "aligncenter",
            "wj-align-center",
        ),
        (
            FloatAlignment::try_from("f<").unwrap(),
            "floatleft",
            "wj-float-left",
        ),
        (
            FloatAlignment::try_from("f>").unwrap(),
            "floatright",
            "wj-float-right",
        ),
        (
            FloatAlignment {
                align: Alignment::Center,
                float: true,
                recognized: true,
            },
            "floatcenter",
            "wj-float-center",
        ),
    ];

    for (alignment, wd_class, wj_class) in cases {
        assert_eq!(alignment.wd_html_class(), wd_class);
        assert_eq!(alignment.wj_html_class(), wj_class);
    }

    let justify_float = FloatAlignment {
        align: Alignment::Justify,
        float: true,
        recognized: true,
    };
    let justify = FloatAlignment {
        align: Alignment::Justify,
        float: false,
        recognized: true,
    };
    assert_eq!(justify.wd_html_class(), "aligncenter");
    assert_eq!(justify_float.wd_html_class(), "floatcenter");
    assert_eq!(justify_float.wj_html_class(), "wj-float-justify");
    assert_eq!(
        FloatAlignment::try_from("F<"),
        Ok(FloatAlignment {
            align: Alignment::Left,
            float: true,
            recognized: false,
        }),
    );
    assert_eq!(
        FloatAlignment::try_from("f="),
        Ok(FloatAlignment {
            align: Alignment::Center,
            float: true,
            recognized: true,
        }),
    );
    assert_eq!(FloatAlignment::try_from("=="), Err(()));
}

#[test]
fn str_parse_delegates_to_alignment_try_from() {
    assert_eq!("<".parse::<Alignment>(), Ok(Alignment::Left));
    assert_eq!(
        "f=".parse::<FloatAlignment>(),
        Ok(FloatAlignment {
            align: Alignment::Center,
            float: true,
            recognized: true,
        }),
    );
    assert_eq!("bad".parse::<Alignment>(), Err(()));
    assert_eq!("bad".parse::<FloatAlignment>(), Err(()));
}
