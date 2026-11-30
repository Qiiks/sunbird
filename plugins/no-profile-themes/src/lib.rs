use std::cell::RefCell;

use exports::sunbird::plugin::rewrite_handler;
use serde_json::Value as Json;
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   gateway::{
      Filter,
      Payload,
      Subscription,
      subscribe_raw,
   },
   host::current_user,
   rewrite::{
      intercept_raw,
      set_raw_json,
   },
   settings::{
      self,
      Kind,
      Spec,
      Value,
   },
};

sunbird_sdk::plugin! {
   plugin: NoProfileThemes,
   grants: [rewrite, discord_write],
   description: "Strips profile themes, effects, avatar decorations, and name styles",
   version: "0.3.0",
   author: "amaanq",
   tags: Hook,
}

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   Rewrite,
   ReadSelf,
}

const THEMING: [&str; 5] = [
   "avatar_decoration_data",
   "collectibles",
   "display_name_styles",
   "theme_colors",
   "profile_effect",
];

const EVENTS: [&str; 15] = [
   "READY_SUPPLEMENTAL",
   "INITIAL_GUILD",
   "GUILD_CREATE",
   "MESSAGE_CREATE",
   "MESSAGE_UPDATE",
   "GUILD_MEMBER_ADD",
   "GUILD_MEMBER_UPDATE",
   "GUILD_MEMBERS_CHUNK",
   "GUILD_MEMBER_LIST_UPDATE",
   "PRESENCE_UPDATE",
   "PRESENCES_REPLACE",
   "THREAD_MEMBERS_UPDATE",
   "CHANNEL_CREATE",
   "RELATIONSHIP_ADD",
   "RELATIONSHIP_UPDATE",
];

thread_local! {
   static SELF: RefCell<Option<u64>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static INTERCEPTORS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

fn snowflake_str(value: &Json) -> Option<String> {
   match value {
      Json::String(text) => Some(text.clone()),
      Json::Number(number) => Some(number.to_string()),
      _ => None,
   }
}

fn keep_own() -> bool {
   matches!(settings::get("keepOwn"), Value::Switch(true))
}

fn strip(value: &mut Json, parent: Option<String>) {
   match value {
      Json::Array(items) => {
         for item in items {
            strip(item, parent.clone());
         }
      },
      Json::Object(map) => {
         let owner = map
            .get("user")
            .and_then(|user| user.get("id"))
            .and_then(snowflake_str)
            .or_else(|| map.get("id").and_then(snowflake_str))
            .or(parent);
         let keep = keep_own()
            && owner.is_some()
            && SELF.with(|self_id| self_id.borrow().map(|id| id.to_string())) == owner;
         let keys = map.keys().cloned().collect::<Vec<_>>();
         for key in keys {
            if !keep && THEMING.contains(&key.as_str()) {
               map.remove(&key);
            }
         }
         let children = map.values_mut().collect::<Vec<_>>();
         for child in children {
            strip(child, owner.clone());
         }
      },
      _ => {},
   }
}

struct NoProfileThemes;

impl Plugin for NoProfileThemes {
   async fn init() -> Result<(), String> {
      settings::define(&[Spec {
         key:         "keepOwn".to_owned(),
         title:       "Keep my own".to_owned(),
         description: Some("Leave your own profile theming in place".to_owned()),
         kind:        Kind::Switch(true),
      }]);
      SELF.set(current_user());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      for name in EVENTS {
         let hook = intercept_raw(Hook::Rewrite.into(), name, all)?;
         hooks.push(hook);
      }
      let read_self = subscribe_raw(Hook::ReadSelf.into(), "READY_SUPPLEMENTAL", all)?;
      hooks.push(read_self);
      HOOKS.set(hooks);
      let interceptors = vec![
         intercept_responses(Hook::Rewrite.into(), &Route {
            method:   Some(Method::Get),
            prefix:   Some("/users/".to_owned()),
            suffix:   Some("/profile".to_owned()),
            contains: None,
         }),
         intercept_responses(Hook::Rewrite.into(), &Route {
            method:   Some(Method::Get),
            prefix:   Some("/channels/".to_owned()),
            suffix:   Some("/messages".to_owned()),
            contains: None,
         }),
      ];
      INTERCEPTORS.set(interceptors);
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      let raw = payload.raw_json();
      let Ok(mut json) = serde_json::from_str::<Json>(&raw) else {
         return rewrite_handler::Verdict::Keep;
      };
      strip(&mut json, None);
      let _ = set_raw_json(payload, &json.to_string());
      rewrite_handler::Verdict::Keep
   }

   async fn gateway_event(tag: Hook, _payload: &Payload) {
      if tag == Hook::ReadSelf {
         SELF.set(current_user());
      }
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: sunbird::plugin::discord::Request,
      status: u16,
      body: &sunbird::plugin::entities::Body,
   ) -> Option<Response> {
      if !(200..300).contains(&status) {
         return None;
      }
      let text = body.text()?;
      if !THEMING.iter().any(|key| text.contains(key)) {
         return None;
      }
      let Ok(mut parsed) = serde_json::from_str::<Json>(&text) else {
         return None;
      };
      strip(&mut parsed, None);
      Some(Response {
         status,
         body: parsed.to_string(),
      })
   }
}
