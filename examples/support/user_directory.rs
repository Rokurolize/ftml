use ftml::data::UserInfo;
use ftml::render::{UserInfoResolver, wikidot_user_slug};
use serde::Deserialize;
use std::borrow::Cow;
use std::collections::HashMap;

#[derive(Debug, Deserialize)]
struct RecordedUser {
    id: i64,
    name: String,
    avatar: Option<String>,
}

#[derive(Debug, Deserialize)]
pub struct UserDirectory(HashMap<String, Option<RecordedUser>>);

impl UserInfoResolver for UserDirectory {
    fn user_info(&self, name: &str) -> Option<UserInfo<'static>> {
        if !name.is_ascii() {
            return None;
        }
        let slug = wikidot_user_slug(name);
        let user = self.0.get(&slug)?.as_ref()?;
        // A recorded avatar is the hash Wikidot serves through avatar.php;
        // without one the fallback placeholder data URI stands.
        let user_avatar_data = match &user.avatar {
            Some(hash) => Cow::Owned(format!(
                "https://www.wikidot.com/avatar.php?userid={}&size=small&v={hash}",
                user.id
            )),
            None => UserInfo::fallback().user_avatar_data,
        };
        Some(UserInfo {
            user_id: user.id,
            user_name: Cow::Owned(user.name.clone()),
            user_profile_url: Cow::Owned(format!(
                "https://www.wikidot.com/user:info/{slug}"
            )),
            user_slug: Cow::Owned(slug),
            user_avatar_data,
            ..UserInfo::fallback()
        })
    }
}
