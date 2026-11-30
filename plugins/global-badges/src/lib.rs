use std::{
   cell::RefCell,
   collections::{
      BTreeMap,
      HashSet,
   },
};

use serde::{
   Deserialize,
   Serialize,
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
   log::{
      Level,
      write,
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

#[derive(Deserialize, Serialize)]
struct BadgeEntry {
   #[serde(rename = "mod", skip_serializing_if = "Option::is_none")]
   mod_name: Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   badge:    Option<String>,
   #[serde(skip_serializing_if = "Option::is_none")]
   tooltip:  Option<String>,
}

#[derive(Clone)]
struct Badge {
   uri:    String,
   name:   String,
   source: String,
}

impl Badge {
   fn id(&self) -> u64 {
      let mut hash: u32 = 2166136261;
      for ch in self.uri.chars() {
         hash ^= ch as u32;
         hash = hash.wrapping_mul(16777619);
      }
      BADGE_ID_BASE + u64::from(hash % 1_000_000_000)
   }

   fn animated(&self) -> bool {
      let lower = self.uri.to_ascii_lowercase();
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

   fn url(&self, animated: bool) -> String {
      format!(
         "https://cdn.discordapp.com/badge-icons/phx_u_{}{}",
         to_hex(&self.uri),
         if animated { ".gif" } else { ".png" }
      )
   }

   fn display_name(&self) -> String {
      if role_badge(&self.name)
         && !self
            .name
            .to_ascii_lowercase()
            .starts_with(&self.source.to_ascii_lowercase())
      {
         format!("{} {}", self.source, self.name)
      } else {
         self.name.clone()
      }
   }
}

fn allowed_art(uri: &str) -> bool {
   let lower = uri.to_ascii_lowercase();
   let Some(rest) = lower.strip_prefix("https://") else {
      return false;
   };
   let Some(end) = rest.find(['/', ':', '?', '#']) else {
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

fn provider_name(mod_name: &str) -> String {
   PROVIDER_NAMES
      .iter()
      .find(|(key, _)| *key == mod_name)
      .map(|(_, name)| (*name).to_owned())
      .unwrap_or_else(|| mod_name.to_owned())
}

fn parse_badges(entries: &[BadgeEntry], badge_vault: bool) -> Vec<Badge> {
   let mut badges = Vec::new();
   let mut seen = HashSet::new();
   for entry in entries {
      let Some(mod_raw) = entry.mod_name.as_deref() else {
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
      let Some(tooltip_raw) = entry.tooltip.as_deref() else {
         continue;
      };
      let name = tooltip_raw.trim().to_owned();
      let uri = ART_OVERRIDES
         .iter()
         .find(|(key, _)| *key == format!("{mod_name}:{}", name.to_ascii_lowercase()))
         .map(|(_, uri)| (*uri).to_owned())
         .unwrap_or_else(|| entry.badge.as_deref().unwrap_or("").trim().to_owned());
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

#[derive(Deserialize, Serialize)]
struct Cache {
   at:    u64,
   users: BTreeMap<String, Vec<BadgeEntry>>,
}

#[derive(Deserialize)]
struct ApiResponse {
   users: BTreeMap<String, Vec<BadgeEntry>>,
}

struct State {
   users:      BTreeMap<String, Vec<BadgeEntry>>,
   refresh_at: u64,
   hooks:      Option<(Interceptor, Interceptor)>,
}

type Interceptor = sunbird::plugin::discord::Interceptor;

thread_local! {
   static STATE: RefCell<State> = const { RefCell::new(State {
      users:      BTreeMap::new(),
      refresh_at: 0,
      hooks:      None,
   }) };
}

fn read_cache() {
   let Some(json) = storage::get(CACHE_KEY) else {
      return;
   };
   let Ok(cached) = serde_json::from_str::<Cache>(&json) else {
      return;
   };
   if cached.users.is_empty() {
      return;
   }
   STATE.with_borrow_mut(|state| {
      state.users = cached.users;
      state.refresh_at = cached.at + TTL;
   });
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
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   };
   if response.status != 200 {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   }
   let Ok(body) = serde_json::from_slice::<ApiResponse>(&response.body) else {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   };
   if body.users.is_empty() {
      STATE.with_borrow_mut(|state| state.refresh_at = now() + RETRY_DELAY);
      return;
   }
   let cache = Cache {
      at:    now(),
      users: body.users,
   };
   match serde_json::to_string(&cache) {
      Ok(saved) => {
         if let Err(err) = storage::set(CACHE_KEY, &saved) {
            write(
               Level::Warn,
               &format!("saving the badge cache: {}", err.name()),
            );
         }
      },
      Err(err) => write(Level::Warn, &format!("saving the badge cache: {err}")),
   }
   STATE.with_borrow_mut(|state| {
      state.users = cache.users;
      state.refresh_at = now() + TTL;
   });
}

fn badges_for(user_id: &str) -> Vec<Badge> {
   let badge_vault = matches!(settings::get("badgeVault"), SettingValue::Switch(true));
   STATE.with_borrow(|state| {
      let Some(entries) = state.users.get(user_id) else {
         return vec![];
      };
      parse_badges(entries, badge_vault)
   })
}

enum UserRoute {
   Profile { id: String },
   Badges { id: String },
}

impl UserRoute {
   fn parse(path: &str) -> Option<Self> {
      let rest = path.strip_prefix("/users/")?;
      let (id, tail) = rest.split_once('/')?;
      let kind =
         if tail == "profile" || tail.starts_with("profile?") || tail.starts_with("profile#") {
            0
         } else if tail == "badges" || tail.starts_with("badges?") || tail.starts_with("badges#") {
            1
         } else {
            return None;
         };
      if id == "@me" {
         if kind == 1 {
            return None;
         }
         let id = current_user()?.to_string();
         return Some(Self::Profile { id });
      }
      if !id.chars().all(|ch| ch.is_ascii_digit()) {
         return None;
      }
      Some(if kind == 0 {
         Self::Profile { id: id.to_owned() }
      } else {
         Self::Badges { id: id.to_owned() }
      })
   }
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
      if now() >= STATE.with_borrow(|state| state.refresh_at) {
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
      STATE.with_borrow_mut(|state| state.hooks = Some((profile, badges)));
      Ok(())
   }

   async fn discord_rewrite_response(
      _tag: u32,
      request: DiscordRequest,
      response: Response,
   ) -> Option<Response> {
      let path = request.path.as_str();
      let route = UserRoute::parse(path)?;
      match route {
         UserRoute::Profile { id } => {
            if response.status < 200 || response.status >= 300 {
               return None;
            }
            let Ok(mut data) = serde_json::from_str::<Value>(&response.body) else {
               return None;
            };
            if !data.is_object() {
               return None;
            }
            let extra = badges_for(&id);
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
                     "id": badge.id().to_string(),
                     "description": badge.display_name(),
                     "icon": format!("phx_u_{}", to_hex(&badge.uri)),
                     "simple_icon_url": badge.uri,
                  })
               })
               .collect::<Vec<_>>();
            let mut badges = injected;
            badges.extend(existing);
            data["badges"] = Value::Array(badges);
            Some(Response {
               status: response.status,
               body:   data.to_string(),
            })
         },
         UserRoute::Badges { id } => {
            let no_badges = response.status == 404;
            if !no_badges && (response.status < 200 || response.status >= 300) {
               return None;
            }
            let extra = badges_for(&id);
            if extra.is_empty() {
               return None;
            }
            let mut data = if no_badges {
               json!({})
            } else {
               let Ok(data) = serde_json::from_str::<Value>(&response.body) else {
                  return None;
               };
               if !data.is_object() {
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
                     "badge_id": badge.id(),
                     "name": badge.display_name(),
                     "description": if show_custom { format!("Badge from {}.", badge.source) } else { String::new() },
                     "rarity": 5,
                     "simple_icon_url": badge.url(false),
                     "simple_icon_raster_url": badge.url(false),
                     "complex_icon_static_url": badge.url(false),
                     "is_earnable": true,
                     "owned": true,
                     "hidden": false,
                  });
                  if show_custom {
                     entry["info_label"] = Value::String(badge.source.clone());
                  }
                  if badge.animated() {
                     entry["complex_icon_animated_url"] = Value::String(badge.url(true));
                  }
                  entry
               })
               .collect::<Vec<_>>();
            let mut badges = injected;
            badges.extend(existing);
            data["badges"] = Value::Array(badges);
            Some(Response {
               status: if no_badges { 200 } else { response.status },
               body:   data.to_string(),
            })
         },
      }
   }
}
