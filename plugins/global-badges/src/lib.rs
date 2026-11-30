use std::cell::{
   Cell,
   RefCell,
};

use serde_json::{
   Value,
   json,
};
use sunbird::plugin::{
   discord::{
      Method,
      Request as DiscordRequest,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   host::{
      current_user,
      now,
   },
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
   },
   settings::{
      self,
      Kind,
      Spec,
      Value as SettingValue,
   },
   storage,
};

sunbird_sdk::plugin! {
   plugin: GlobalBadges,
   grants: [discord_write, http],
   description: "Shows user badges from other Discord client mods on profiles",
   version: "0.5.8",
   author: "iFlex0x, wolfieeeeeeee",
   warning: "Fetches badges from Equibadges (badges.equicord.org)",
}

const API: &str = "https://badges.equicord.org/users";
const TTL: u64 = 6 * 60 * 60 * 1000;
const RETRY_DELAY: u64 = 30 * 1000;
const BADGE_ID_BASE: u64 = 900_000;
const CACHE_KEY: &str = "equibadges";

const ART_OVERRIDES: [(&str, &str); 1] = [(
   "vencord:vencord contributor",
   "https://cdn.discordapp.com/emojis/1562267648857997356.webp?size=128",
)];

const ART_HOSTS: [&str; 6] = [
   "*.equicord.org",
   "badges.vencord.dev",
   "gb.obamabot.me",
   "nekocord.dev",
   "codeberg.org",
   "paicord.llsc12.me",
];

const PROVIDER_NAMES: [(&str, &str); 17] = [
   ("aliucord", "Aliucord"),
   ("equicord", "Equicord"),
   ("nekocord", "Nekocord"),
   ("raincord", "Raincord"),
   ("replugged", "Replugged"),
   ("reviewdb", "ReviewDB"),
   ("vencord", "Vencord"),
   ("enmity", "Enmity"),
   ("velocity", "Velocity"),
   ("aero", "Aero"),
   ("goosemod", "GooseMod"),
   ("vendroidenhanced", "Vendroid Enhanced"),
   ("paicord", "Paicord"),
   ("revenge", "Revenge"),
   ("betterdiscord", "BetterDiscord"),
   ("record", "ReCord"),
   ("bunny", "Bunny"),
];

struct Badge {
   uri:    String,
   name:   String,
   source: String,
}

fn is_record(value: &Value) -> bool {
   value.is_object()
}

fn allowed_art(uri: &str) -> bool {
   let lower = uri.to_ascii_lowercase();
   let Some(rest) = lower.strip_prefix("https://") else {
      return false;
   };
   let Some(end) = rest.find(|c: char| c == '/' || c == ':' || c == '?' || c == '#') else {
      return false;
   };
   let host = &rest[..end];
   if host.is_empty() {
      return false;
   }
   host == "cdn.discordapp.com"
      || ART_HOSTS.iter().any(|allowed| {
         if allowed.starts_with("*.") {
            host.ends_with(&allowed[1..])
         } else {
            host == *allowed
         }
      })
}

fn to_hex(text: &str) -> String {
   let mut out = String::with_capacity(text.len() * 2);
   for ch in text.chars() {
      out.push_str(&format!("{:02x}", ch as u32));
   }
   out
}

fn badge_id(uri: &str) -> u64 {
   let mut hash: u32 = 2166136261;
   for ch in uri.chars() {
      hash ^= ch as u32;
      hash = hash.wrapping_mul(16777619);
   }
   BADGE_ID_BASE + u64::from(hash % 1_000_000_000)
}

fn badge_url(uri: &str, animated: bool) -> String {
   format!(
      "https://cdn.discordapp.com/badge-icons/phx_u_{}{}",
      to_hex(uri),
      if animated { ".gif" } else { ".png" }
   )
}

fn provider_name(mod_name: &str) -> String {
   PROVIDER_NAMES
      .iter()
      .find(|(key, _)| *key == mod_name)
      .map(|(_, name)| (*name).to_owned())
      .unwrap_or_else(|| mod_name.to_owned())
}

fn parse_badges(entries: &Value, badge_vault: bool) -> Vec<Badge> {
   let Some(entries) = entries.as_array() else {
      return vec![];
   };
   let mut badges = Vec::new();
   let mut seen = std::collections::HashSet::new();
   for entry in entries {
      if !is_record(entry) {
         continue;
      }
      let Some(mod_raw) = entry.get("mod").and_then(Value::as_str) else {
         continue;
      };
      let Some(badge_raw) = entry.get("badge").and_then(Value::as_str) else {
         continue;
      };
      let Some(tooltip_raw) = entry.get("tooltip").and_then(Value::as_str) else {
         continue;
      };
      let mod_name = mod_raw.trim().to_ascii_lowercase();
      if mod_name.is_empty() || mod_name == "discord" {
         continue;
      }
      if mod_name == "badgevault" && !badge_vault {
         continue;
      }
      let source = provider_name(&mod_name);
      let name = tooltip_raw.trim().to_owned();
      let uri = ART_OVERRIDES
         .iter()
         .find(|(key, _)| *key == format!("{mod_name}:{}", name.to_ascii_lowercase()))
         .map(|(_, uri)| (*uri).to_owned())
         .unwrap_or_else(|| badge_raw.trim().to_owned());
      if name.is_empty() || !allowed_art(&uri) || !seen.insert(uri.clone()) {
         continue;
      }
      badges.push(Badge { uri, name, source });
   }
   badges
}

fn role_badge(name: &str) -> bool {
   let lower = name.to_ascii_lowercase();
   for term in [
      "contributor",
      "early user",
      "developer",
      "dev",
      "donor",
      "donator",
      "staff",
      "team",
   ] {
      let mut start = 0;
      while let Some(at) = lower[start..].find(term) {
         let pos = start + at;
         let before = pos
            .checked_sub(1)
            .map(|i| lower.as_bytes()[i])
            .unwrap_or(b' ');
         let after = pos + term.len();
         let after_char = lower.as_bytes().get(after).copied().unwrap_or(b' ');
         if !before.is_ascii_alphanumeric() && !after_char.is_ascii_alphanumeric() {
            return true;
         }
         start = after;
      }
   }
   false
}

fn animated_uri(uri: &str) -> bool {
   let lower = uri.to_ascii_lowercase();
   let bytes = lower.as_bytes();
   for (i, _) in lower.match_indices(".gif") {
      let after = i + 4;
      if after >= bytes.len() || matches!(bytes[after], b'?' | b'#') {
         return true;
      }
   }
   for (i, _) in lower.match_indices(".webp") {
      let after = i + 5;
      if after >= bytes.len() || matches!(bytes[after], b'?' | b'#') {
         return true;
      }
   }
   false
}

fn display_name(badge: &Badge) -> String {
   if role_badge(&badge.name)
      && !badge
         .name
         .to_ascii_lowercase()
         .starts_with(&badge.source.to_ascii_lowercase())
   {
      format!("{} {}", badge.source, badge.name)
   } else {
      badge.name.clone()
   }
}

thread_local! {
   static USERS: RefCell<Value> = RefCell::new(Value::Object(serde_json::Map::new()));
   static REFRESH_AT: Cell<u64> = const { Cell::new(0) };
   static HOOKS: RefCell<Option<(Interceptor, Interceptor)>> = const { RefCell::new(None) };
}

type Interceptor = sunbird::plugin::discord::Interceptor;

fn read_cache() {
   let Some(json) = storage::get(CACHE_KEY) else {
      return;
   };
   let Ok(cached) = serde_json::from_str::<Value>(&json) else {
      return;
   };
   let Some(at) = cached.get("at").and_then(Value::as_u64) else {
      return;
   };
   let Some(users) = cached.get("users").filter(|users| is_record(users)) else {
      return;
   };
   if users.as_object().is_none_or(|map| map.is_empty()) {
      return;
   }
   USERS.set(users.clone());
   REFRESH_AT.set(at + TTL);
}

async fn refresh_users() {
   let response = sunbird::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     API.to_owned(),
      headers: vec![],
      body:    None,
   })
   .await;
   let Ok(response) = response else {
      REFRESH_AT.set(now() + RETRY_DELAY);
      return;
   };
   if response.status != 200 {
      REFRESH_AT.set(now() + RETRY_DELAY);
      return;
   }
   let Ok(body) = serde_json::from_slice::<Value>(&response.body) else {
      REFRESH_AT.set(now() + RETRY_DELAY);
      return;
   };
   let Some(users) = body.get("users").filter(|users| is_record(users)) else {
      REFRESH_AT.set(now() + RETRY_DELAY);
      return;
   };
   if users.as_object().is_none_or(|map| map.is_empty()) {
      REFRESH_AT.set(now() + RETRY_DELAY);
      return;
   }
   USERS.set(users.clone());
   REFRESH_AT.set(now() + TTL);
   let _ = storage::set(
      CACHE_KEY,
      &json!({ "at": now(), "users": users }).to_string(),
   );
}

fn badges_for(user_id: &str) -> Vec<Badge> {
   let badge_vault = matches!(settings::get("badgeVault"), SettingValue::Switch(true));
   let users = USERS.with_borrow(|users| users.clone());
   let Some(entries) = users.get(user_id) else {
      return vec![];
   };
   parse_badges(entries, badge_vault)
}

fn user_id_from_path(path: &str) -> Option<String> {
   let rest = path.strip_prefix("/users/")?;
   let (id, tail) = rest.split_once('/')?;
   if !(tail == "profile" || tail == "badges")
      && !tail.starts_with("profile?")
      && !tail.starts_with("badges?")
      && !tail.starts_with("profile#")
      && !tail.starts_with("badges#")
   {
      return None;
   }
   if id == "@me" {
      return current_user().map(|id| id.to_string());
   }
   if id.chars().all(|ch| ch.is_ascii_digit()) {
      return Some(id.to_owned());
   }
   None
}

fn show_custom() -> bool {
   matches!(settings::get("showCustom"), SettingValue::Switch(true))
}

struct GlobalBadges;

impl Plugin for GlobalBadges {
   async fn init() -> Result<(), String> {
      settings::define(&[
         Spec {
            key:         "showCustom".to_owned(),
            title:       "Badge source".to_owned(),
            description: Some(
               "Show where community badges came from in Badge Directory".to_owned(),
            ),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "badgeVault".to_owned(),
            title:       "BadgeVault badges".to_owned(),
            description: Some("Show BadgeVault badges, which any user can make".to_owned()),
            kind:        Kind::Switch(false),
         },
      ]);
      read_cache();
      if now() >= REFRESH_AT.get() {
         refresh_users().await;
      }
      let profile = intercept_responses(0, &Route {
         method:   Some(Method::Get),
         prefix:   Some("/users/".to_owned()),
         suffix:   Some("/profile".to_owned()),
         contains: None,
      });
      let badges = intercept_responses(0, &Route {
         method:   Some(Method::Get),
         prefix:   Some("/users/".to_owned()),
         suffix:   Some("/badges".to_owned()),
         contains: None,
      });
      HOOKS.set(Some((profile, badges)));
      Ok(())
   }

   async fn discord_rewrite_response(
      _tag: u32,
      request: DiscordRequest,
      response: Response,
   ) -> Option<Response> {
      let path = request.path.as_str();
      if path.ends_with("/profile") || path.contains("/profile?") || path.contains("/profile#") {
         if response.status < 200 || response.status >= 300 {
            return None;
         }
         let Some(user_id) = user_id_from_path(path) else {
            return None;
         };
         let Ok(mut data) = serde_json::from_str::<Value>(&response.body) else {
            return None;
         };
         if !is_record(&data) {
            return None;
         }
         let extra = badges_for(&user_id);
         if extra.is_empty() {
            return None;
         }
         let existing = data
            .get("badges")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
         let injected = extra
            .iter()
            .map(|badge| {
               json!({
                  "id": badge_id(&badge.uri).to_string(),
                  "description": display_name(badge),
                  "icon": format!("phx_u_{}", to_hex(&badge.uri)),
                  "simple_icon_url": badge.uri,
               })
            })
            .collect::<Vec<_>>();
         let mut badges = injected;
         badges.extend(existing);
         data["badges"] = Value::Array(badges);
         return Some(Response {
            status: response.status,
            body:   serde_json::to_string(&data).unwrap_or_default(),
         });
      }
      if path.ends_with("/badges") || path.contains("/badges?") || path.contains("/badges#") {
         if path.starts_with("/users/@me/") {
            return None;
         }
         let no_badges = response.status == 404;
         if !no_badges && (response.status < 200 || response.status >= 300) {
            return None;
         }
         let Some(user_id) = user_id_from_path(path) else {
            return None;
         };
         let extra = badges_for(&user_id);
         if extra.is_empty() {
            return None;
         }
         let mut data = if no_badges {
            json!({})
         } else {
            let Ok(data) = serde_json::from_str::<Value>(&response.body) else {
               return None;
            };
            if !is_record(&data) {
               return None;
            }
            data
         };
         let existing = data
            .get("badges")
            .and_then(Value::as_array)
            .cloned()
            .unwrap_or_default();
         let show_custom = show_custom();
         let injected = extra
            .iter()
            .map(|badge| {
               let mut entry = json!({
                  "badge_id": badge_id(&badge.uri),
                  "name": display_name(badge),
                  "description": if show_custom { format!("Badge from {}.", badge.source) } else { String::new() },
                  "rarity": 5,
                  "simple_icon_url": badge_url(&badge.uri, false),
                  "simple_icon_raster_url": badge_url(&badge.uri, false),
                  "complex_icon_static_url": badge_url(&badge.uri, false),
                  "is_earnable": true,
                  "owned": true,
                  "hidden": false,
               });
               if show_custom {
                  entry["info_label"] = Value::String(badge.source.clone());
               }
               if animated_uri(&badge.uri) {
                  entry["complex_icon_animated_url"] = Value::String(badge_url(&badge.uri, true));
               }
               entry
            })
            .collect::<Vec<_>>();
         let mut badges = injected;
         badges.extend(existing);
         data["badges"] = Value::Array(badges);
         return Some(Response {
            status: if no_badges { 200 } else { response.status },
            body:   serde_json::to_string(&data).unwrap_or_default(),
         });
      }
      None
   }
}
