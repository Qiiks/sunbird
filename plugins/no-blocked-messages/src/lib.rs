use std::cell::RefCell;

use exports::sunbird::plugin::rewrite_handler;
use serde_json::{
   Value as Json,
   json,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_responses,
   gateway::{
      Event,
      Filter,
      Payload,
      Subscription,
   },
   host::now,
   rewrite::{
      intercept,
      intercept_raw,
   },
   settings::{
      self,
      Kind,
      Spec,
      Value,
   },
   storage,
};

sunbird_sdk::plugin! {
   plugin: NoBlockedMessages,
   grants: [rewrite, discord_write],
   description: "Hides messages from blocked (and optionally ignored) users completely",
   version: "1.1.0",
   author: "Nachtasyl",
   tags: Hook,
}

#[derive(Clone, Copy, PartialEq, Eq, sunbird_sdk::Tag)]
enum Hook {
   MessageCreate,
   MessageUpdate,
   RelationshipAdd,
   RelationshipUpdate,
   RelationshipRemove,
   RelationshipsGet,
   MessagesGet,
}

const REL_BLOCKED: u64 = 2;
const CACHE_KEY: &str = "relationships";
const TOP_UP_PAGES: usize = 3;
const TOP_UP_BUDGET_MS: u64 = 2500;

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::new());
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static INTERCEPTORS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

struct State {
   blocked: Vec<String>,
   ignored: Vec<String>,
   retry:   bool,
}

impl State {
   fn new() -> State {
      State {
         blocked: Vec::new(),
         ignored: Vec::new(),
         retry:   false,
      }
   }

   fn should_hide(&self, user_id: Option<&str>) -> bool {
      let Some(user_id) = user_id else {
         return false;
      };
      self.blocked.iter().any(|id| id == user_id)
         || (apply_to_ignored() && self.ignored.iter().any(|id| id == user_id))
   }

   fn apply_relationship(&mut self, rel: &Json) {
      let Some(id) = relationship_id(rel) else {
         return;
      };
      let blocked = rel.get("type").and_then(Json::as_u64) == Some(REL_BLOCKED);
      self.blocked.retain(|existing| existing != &id);
      if blocked {
         self.blocked.push(id.clone());
      }
      let ignored = rel
         .get("user_ignored")
         .and_then(Json::as_bool)
         .unwrap_or(false);
      self.ignored.retain(|existing| existing != &id);
      if ignored {
         self.ignored.push(id);
      }
   }

   fn remove_relationship(&mut self, rel: &Json) {
      let Some(id) = relationship_id(rel) else {
         return;
      };
      self.blocked.retain(|existing| existing != &id);
      self.ignored.retain(|existing| existing != &id);
   }

   fn replace_from_list(&mut self, list: &[Json]) {
      self.blocked.clear();
      self.ignored.clear();
      for rel in list {
         self.apply_relationship(rel);
      }
      let _ = storage::set(
         CACHE_KEY,
         &json!({ "blocked": self.blocked, "ignored": self.ignored }).to_string(),
      );
   }

   fn read_cache(&mut self) {
      let Some(cached) = storage::get(CACHE_KEY) else {
         return;
      };
      let Ok(cached) = serde_json::from_str::<Json>(&cached) else {
         return;
      };
      if let Some(blocked) = cached.get("blocked").and_then(Json::as_array) {
         for id in blocked {
            if let Some(id) = id.as_str() {
               self.blocked.push(id.to_owned());
            }
         }
      }
      if let Some(ignored) = cached.get("ignored").and_then(Json::as_array) {
         for id in ignored {
            if let Some(id) = id.as_str() {
               self.ignored.push(id.to_owned());
            }
         }
      }
   }
}

fn apply_to_ignored() -> bool {
   matches!(settings::get("applyToIgnored"), Value::Switch(true))
}

fn snowflake_str(value: &Json) -> Option<String> {
   match value {
      Json::String(id) => Some(id.clone()),
      Json::Number(id) => Some(id.to_string()),
      _ => None,
   }
}

fn relationship_id(rel: &Json) -> Option<String> {
   snowflake_str(rel.get("id")?).or_else(|| {
      rel.get("user")
         .and_then(|user| user.get("id"))
         .and_then(snowflake_str)
   })
}

fn author_id(message: &Json) -> Option<String> {
   message
      .get("author")
      .and_then(|author| author.get("id"))
      .and_then(snowflake_str)
}

fn visible(list: &[Json]) -> Vec<Json> {
   list
      .iter()
      .filter(|message| {
         !STATE.with(|state| state.borrow().should_hide(author_id(message).as_deref()))
      })
      .cloned()
      .collect()
}

fn query_of(path: &str) -> Vec<(String, String)> {
   let Some(query) = path.split('?').nth(1) else {
      return Vec::new();
   };
   query
      .split('&')
      .filter(|pair| !pair.is_empty())
      .map(|pair| {
         let mut parts = pair.splitn(2, '=');
         let key = parts.next().unwrap_or_default().to_owned();
         let value = parts.next().unwrap_or_default().to_owned();
         (key, value)
      })
      .collect()
}

fn query_value(query: &[(String, String)], key: &str) -> Option<String> {
   query
      .iter()
      .find(|(existing, _)| existing == key)
      .map(|(_, value)| value.clone())
}

async fn load_relationships() -> Result<(), String> {
   let response = sunbird::plugin::discord::get("/users/@me/relationships".to_owned()).await?;
   if !(200..300).contains(&response.status) {
      return Err(format!("relationships HTTP {}", response.status));
   }
   let Ok(data) = serde_json::from_str::<Json>(&response.body) else {
      return Err("relationships JSON".to_owned());
   };
   if let Some(list) = data.as_array() {
      STATE.with_borrow_mut(|state| state.replace_from_list(list));
   }
   Ok(())
}

async fn full_page(channel_path: &str, direction: &str, page: &[Json]) -> Option<Vec<Json>> {
   let started = now();
   let mut kept = visible(page);
   let mut raw = page.to_vec();
   for _ in 0..TOP_UP_PAGES {
      if kept.len() >= page.len() {
         break;
      }
      if now() - started > TOP_UP_BUDGET_MS {
         return None;
      }
      let anchor = if direction == "before" {
         raw.last()
            .and_then(|message| message.get("id"))
            .and_then(snowflake_str)
      } else {
         raw.first()
            .and_then(|message| message.get("id"))
            .and_then(snowflake_str)
      };
      let anchor = anchor?;
      let response =
         sunbird::plugin::discord::get(format!("{channel_path}?limit=100&{direction}={anchor}"))
            .await
            .ok()?;
      if !(200..300).contains(&response.status) {
         return None;
      }
      let Ok(more) = serde_json::from_str::<Json>(&response.body) else {
         return None;
      };
      let more = more.as_array()?;
      raw = more.to_vec();
      let more_visible = visible(more);
      if direction == "before" {
         kept.extend(more_visible);
      } else {
         let mut next = more_visible;
         next.extend(kept);
         kept = next;
      }
      if raw.len() < 100 {
         break;
      }
   }
   if kept.len() < page.len() && raw.len() == 100 {
      return None;
   }
   if direction == "before" {
      kept.truncate(page.len());
   } else {
      let start = kept.len().saturating_sub(page.len());
      kept = kept[start..].to_vec();
   }
   Some(kept)
}

struct NoBlockedMessages;

impl Plugin for NoBlockedMessages {
   async fn init() -> Result<(), String> {
      settings::define(&[Spec {
         key:         "applyToIgnored".to_owned(),
         title:       "Also hide ignored users".to_owned(),
         description: Some(
            "Hide messages from users you marked as Ignored (Discord Ignore), not only Blocked"
               .to_owned(),
         ),
         kind:        Kind::Switch(true),
      }]);
      STATE.with_borrow_mut(|state| state.read_cache());
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      hooks.push(intercept(
         Hook::MessageCreate.into(),
         Event::MessageCreate,
         all,
      )?);
      hooks.push(intercept(
         Hook::MessageUpdate.into(),
         Event::MessageUpdate,
         all,
      )?);
      for (tag, name) in [
         (Hook::RelationshipAdd, "RELATIONSHIP_ADD"),
         (Hook::RelationshipUpdate, "RELATIONSHIP_UPDATE"),
         (Hook::RelationshipRemove, "RELATIONSHIP_REMOVE"),
      ] {
         hooks.push(intercept_raw(tag.into(), name, all)?);
      }
      HOOKS.set(hooks);
      let interceptors = vec![
         intercept_responses(Hook::RelationshipsGet.into(), &Route {
            method:   Some(Method::Get),
            prefix:   Some("/users/@me/relationships".to_owned()),
            suffix:   None,
            contains: None,
         }),
         intercept_responses(Hook::MessagesGet.into(), &Route {
            method:   Some(Method::Get),
            prefix:   Some("/channels/".to_owned()),
            suffix:   Some("/messages".to_owned()),
            contains: None,
         }),
      ];
      INTERCEPTORS.set(interceptors);
      if load_relationships().await.is_err() {
         STATE.with_borrow_mut(|state| state.retry = true);
      }
      Ok(())
   }

   fn rewrite(tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      let raw = payload.raw_json();
      let Ok(json) = serde_json::from_str::<Json>(&raw) else {
         return rewrite_handler::Verdict::Keep;
      };
      match tag {
         Hook::MessageCreate | Hook::MessageUpdate => {
            if STATE.with(|state| state.borrow().should_hide(author_id(&json).as_deref())) {
               rewrite_handler::Verdict::Drop
            } else {
               rewrite_handler::Verdict::Keep
            }
         },
         Hook::RelationshipAdd | Hook::RelationshipUpdate => {
            STATE.with_borrow_mut(|state| state.apply_relationship(&json));
            rewrite_handler::Verdict::Keep
         },
         Hook::RelationshipRemove => {
            STATE.with_borrow_mut(|state| state.remove_relationship(&json));
            rewrite_handler::Verdict::Keep
         },
         _ => rewrite_handler::Verdict::Keep,
      }
   }

   async fn discord_rewrite_response(
      tag: Hook,
      request: Request,
      status: u16,
      body: &sunbird::plugin::entities::Body,
   ) -> Option<Response> {
      if tag == Hook::RelationshipsGet {
         if !(200..300).contains(&status) {
            return None;
         }
         let text = body.text()?;
         let Ok(data) = serde_json::from_str::<Json>(&text) else {
            return None;
         };
         if let Some(list) = data.as_array() {
            STATE.with_borrow_mut(|state| state.replace_from_list(list));
         }
         return None;
      }
      if tag != Hook::MessagesGet {
         return None;
      }
      let retry = STATE.with_borrow_mut(|state| {
         let was = state.retry;
         state.retry = false;
         was
      });
      if retry {
         let _ = load_relationships().await;
      }
      if !(200..300).contains(&status) {
         return None;
      }
      let text = body.text()?;
      let Ok(list) = serde_json::from_str::<Json>(&text) else {
         return None;
      };
      let list = list.as_array()?;
      let page = list.clone();
      if visible(&page).len() == page.len() {
         return None;
      }
      let query = query_of(&request.path);
      let limit = query_value(&query, "limit")
         .and_then(|value| value.parse::<usize>().ok())
         .unwrap_or(50);
      if page.len() < limit {
         return Some(Response {
            status,
            body: json!(visible(&page)).to_string(),
         });
      }
      if query_value(&query, "around").is_some() {
         return None;
      }
      let channel_path = request.path.split('?').next().unwrap_or("").to_owned();
      let direction = if query_value(&query, "after").is_some() {
         "after"
      } else {
         "before"
      };
      let filled = full_page(&channel_path, direction, &page).await?;
      Some(Response {
         status,
         body: json!(filled).to_string(),
      })
   }
}
