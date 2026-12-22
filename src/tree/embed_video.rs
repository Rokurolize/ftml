/*
 * tree/embed_video.rs
 *
 * ftml - Library to parse Wikidot text
 * Copyright (C) 2019-2026 Wikijump Team
 *
 * This program is free software: you can redistribute it and/or modify
 * it under the terms of the GNU Affero General Public License as published by
 * the Free Software Foundation, either version 3 of the License, or
 * (at your option) any later version.
 */

use super::clone::string_to_owned;
use serde::{Deserializer, Serializer};
use sha2::{Digest, Sha256};
use std::borrow::Cow;
use std::fmt::{self, Display, Formatter};

#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub struct SourceSha256([u8; 32]);

impl SourceSha256 {
    pub(crate) fn digest(source: &str) -> Self {
        Self(Sha256::digest(source.as_bytes()).into())
    }

    pub const fn as_bytes(&self) -> &[u8; 32] {
        &self.0
    }

    pub fn to_hex(self) -> String {
        use std::fmt::Write;

        let mut output = String::with_capacity(64);
        for byte in self.0 {
            write!(&mut output, "{byte:02x}").expect("writing to String cannot fail");
        }
        output
    }
}

impl Display for SourceSha256 {
    fn fmt(&self, formatter: &mut Formatter<'_>) -> fmt::Result {
        formatter.write_str(&self.to_hex())
    }
}

impl serde::Serialize for SourceSha256 {
    fn serialize<S>(&self, serializer: S) -> Result<S::Ok, S::Error>
    where
        S: Serializer,
    {
        serializer.serialize_str(&self.to_hex())
    }
}

impl<'de> serde::Deserialize<'de> for SourceSha256 {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        use serde::de::Error;

        let value = <Cow<'_, str> as serde::Deserialize>::deserialize(deserializer)?;
        if value.len() != 64 {
            return Err(D::Error::custom(
                "SHA-256 must contain 64 hexadecimal digits",
            ));
        }
        fn nibble(byte: u8) -> Option<u8> {
            match byte {
                b'0'..=b'9' => Some(byte - b'0'),
                b'a'..=b'f' => Some(byte - b'a' + 10),
                b'A'..=b'F' => Some(byte - b'A' + 10),
                _ => None,
            }
        }

        let mut digest = [0; 32];
        for (pair, output) in value.as_bytes().as_chunks::<2>().0.iter().zip(&mut digest)
        {
            let Some(high) = nibble(pair[0]) else {
                return Err(D::Error::custom("SHA-256 contains a non-hexadecimal digit"));
            };
            let Some(low) = nibble(pair[1]) else {
                return Err(D::Error::custom("SHA-256 contains a non-hexadecimal digit"));
            };
            *output = (high << 4) | low;
        }
        Ok(Self(digest))
    }
}

/// An authored Wikidot `[[embedvideo]]` owner with an opaque payload.
///
/// FTML deliberately does not interpret providers, URLs, or embedded HTML.
#[derive(Serialize, Debug, Clone, PartialEq, Eq, Hash)]
#[serde(rename_all = "kebab-case")]
pub struct EmbedVideo<'t> {
    source: Cow<'t, str>,
    payload: Cow<'t, str>,
    source_sha256: SourceSha256,
}

#[derive(Deserialize)]
#[serde(rename_all = "kebab-case")]
struct EmbedVideoData {
    source: String,
    payload: String,
    source_sha256: SourceSha256,
}

impl<'de, 't> serde::Deserialize<'de> for EmbedVideo<'t> {
    fn deserialize<D>(deserializer: D) -> Result<Self, D::Error>
    where
        D: Deserializer<'de>,
    {
        use serde::de::Error;

        let data = EmbedVideoData::deserialize(deserializer)?;
        if SourceSha256::digest(&data.source) != data.source_sha256 {
            return Err(D::Error::custom(
                "embedvideo source does not match its SHA-256 identity",
            ));
        }
        let payload_start = "[[embedvideo]]".len();
        let payload_end = payload_start + data.payload.len();
        let opener_is_exact = data
            .source
            .get(..payload_start)
            .is_some_and(|opener| opener.eq_ignore_ascii_case("[[embedvideo]]"));
        let payload_is_exact =
            data.source.get(payload_start..payload_end) == Some(data.payload.as_str());
        let closer_is_complete = data
            .source
            .get(payload_end..)
            .is_some_and(|closer| closer.starts_with("[[/") && closer.ends_with("]]"));
        if !opener_is_exact || !payload_is_exact || !closer_is_complete {
            return Err(D::Error::custom(
                "embedvideo payload is not the exact body of its source",
            ));
        }
        Ok(Self {
            source: Cow::Owned(data.source),
            payload: Cow::Owned(data.payload),
            source_sha256: data.source_sha256,
        })
    }
}

impl<'t> EmbedVideo<'t> {
    /// Returns the exact authored block, including its opener and closer.
    pub fn source(&self) -> &str {
        &self.source
    }

    /// Returns the exact uninterpreted bytes between the opener and closer.
    pub fn payload(&self) -> &str {
        &self.payload
    }

    pub const fn source_sha256(&self) -> SourceSha256 {
        self.source_sha256
    }

    pub fn to_owned(&self) -> EmbedVideo<'static> {
        EmbedVideo {
            source: string_to_owned(&self.source),
            payload: string_to_owned(&self.payload),
            source_sha256: self.source_sha256,
        }
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn video_json(source: &str, payload: &str) -> String {
        let hash = SourceSha256::digest(source).to_hex();
        format!(
            r#"{{"source":{},"payload":{},"source-sha256":{}}}"#,
            serde_json::to_string(source).unwrap(),
            serde_json::to_string(payload).unwrap(),
            serde_json::to_string(&hash).unwrap(),
        )
    }

    #[test]
    fn source_sha256_formats_and_round_trips() {
        let digest = SourceSha256::digest("abc");
        let hex = digest.to_hex();
        assert_eq!(hex, digest.to_string());
        assert_eq!(digest.as_bytes().len(), 32);
        let parsed: SourceSha256 =
            serde_json::from_str(&serde_json::to_string(&hex).unwrap()).unwrap();
        assert_eq!(parsed, digest);
        let upper = hex.to_ascii_uppercase();
        let parsed_upper: SourceSha256 =
            serde_json::from_str(&serde_json::to_string(&upper).unwrap()).unwrap();
        assert_eq!(parsed_upper, digest);
        assert!(serde_json::from_str::<SourceSha256>(r#""abcd""#).is_err());
        let mut bad_high = hex.clone();
        bad_high.replace_range(0..1, "g");
        assert!(
            serde_json::from_str::<SourceSha256>(
                &serde_json::to_string(&bad_high).unwrap()
            )
            .is_err()
        );
        let mut bad_low = hex;
        bad_low.replace_range(63..64, "z");
        assert!(
            serde_json::from_str::<SourceSha256>(
                &serde_json::to_string(&bad_low).unwrap()
            )
            .is_err()
        );
    }

    #[test]
    fn embed_video_validates_and_copies_its_source_identity() {
        let source = "[[embedvideo]]payload[[/embedvideo]]";
        let valid = video_json(source, "payload");
        let video: EmbedVideo<'_> = serde_json::from_str(&valid).unwrap();
        assert_eq!(video.source(), source);
        assert_eq!(video.payload(), "payload");
        assert_eq!(video.source_sha256(), SourceSha256::digest(source));
        let owned = video.to_owned();
        assert_eq!(owned, video);
        assert_eq!(
            serde_json::to_value(&owned).unwrap()["source-sha256"],
            SourceSha256::digest(source).to_hex()
        );

        let upper = video_json("[[EmbedVideo]]payload[[/embedvideo]]", "payload");
        let upper: EmbedVideo<'_> = serde_json::from_str(&upper).unwrap();
        assert_eq!(upper.payload(), "payload");

        let mismatched_hash = video_json(source, "payload").replace(
            &SourceSha256::digest(source).to_hex(),
            &SourceSha256::digest("other").to_hex(),
        );
        assert!(serde_json::from_str::<EmbedVideo<'_>>(&mismatched_hash).is_err());
        assert!(
            serde_json::from_str::<EmbedVideo<'_>>(&video_json(source, "other")).is_err()
        );
        assert!(
            serde_json::from_str::<EmbedVideo<'_>>(&video_json(
                "[[embed]]payload[[/embedvideo]]",
                "payload",
            ))
            .is_err()
        );
        assert!(
            serde_json::from_str::<EmbedVideo<'_>>(&video_json(
                "[[embedvideo]]payload[[embed]]",
                "payload",
            ))
            .is_err()
        );
    }
}
