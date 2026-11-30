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
}

const REL_BLOCKED: u64 = 2;
const CACHE_KEY: &str = "relationships";
const TOP_UP_PAGES: usize = 3;
const TOP_UP_BUDGET_MS: u64 = 2500;

thread_local! {
   static BLOCKED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
   static IGNORED: RefCell<Vec<String>> = const { RefCell::new(Vec::new()) };
   static RETRY: RefCell<bool> = const { RefCell::new(false) };
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static INTERCEPTORS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

fn apply_to_ignored() -> bool {
   matches!(settings::get("applyToIgnored"), Value::Switch(true))
}

fn should_hide(user_id: Option<&str>) -> bool {
   let Some(user_id) = user_id else {
      return false;
   };
   BLOCKED.with(|blocked| blocked.borrow().iter().any(|id| id == user_id))
      || (apply_to_ignored()
         && IGNORED.with(|ignored| ignored.borrow().iter().any(|id| id == user_id)))
}

fn author_id(message: &Json) -> Option<String> {
   message
      .get("author")
      .and_then(|author| author.get("id"))
      .and_then(|id| {
         match id {
            Json::String(id) => Some(id.clone()),
            Json::Number(id) => Some(id.to_string()),
            _ => None,
         }
      })
}

fn apply_relationship(rel: &Json) {
   let id = rel
      .get("id")
      .and_then(|id| {
         match id {
            Json::String(id) => Some(id.clone()),
            Json::Number(id) => Some(id.to_string()),
            _ => None,
         }
      })
      .or_else(|| {
         rel.get("user")
            .and_then(|user| user.get("id"))
            .and_then(|id| {
               match id {
                  Json::String(id) => Some(id.clone()),
                  Json::Number(id) => Some(id.to_string()),
                  _ => None,
               }
            })
      });
   let Some(id) = id else {
      return;
   };
   let blocked = rel.get("type").and_then(Json::as_u64) == Some(REL_BLOCKED);
   BLOCKED.with(|blocked_set| {
      let mut blocked_set = blocked_set.borrow_mut();
      blocked_set.retain(|existing| existing != &id);
      if blocked {
         blocked_set.push(id.clone());
      }
   });
   let ignored = rel
      .get("user_ignored")
      .and_then(Json::as_bool)
      .unwrap_or(false);
   IGNORED.with(|ignored_set| {
      let mut ignored_set = ignored_set.borrow_mut();
      ignored_set.retain(|existing| existing != &id);
      if ignored {
         ignored_set.push(id);
      }
   });
}

fn remove_relationship(rel: &Json) {
   let id = rel
      .get("id")
      .and_then(|id| {
         match id {
            Json::String(id) => Some(id.clone()),
            Json::Number(id) => Some(id.to_string()),
            _ => None,
         }
      })
      .or_else(|| {
         rel.get("user")
            .and_then(|user| user.get("id"))
            .and_then(|id| {
               match id {
                  Json::String(id) => Some(id.clone()),
                  Json::Number(id) => Some(id.to_string()),
                  _ => None,
               }
            })
      });
   let Some(id) = id else {
      return;
   };
   BLOCKED.with(|blocked| blocked.borrow_mut().retain(|existing| existing != &id));
   IGNORED.with(|ignored| ignored.borrow_mut().retain(|existing| existing != &id));
}

fn replace_from_list(list: &[Json]) {
   BLOCKED.with(|blocked| blocked.borrow_mut().clear());
   IGNORED.with(|ignored| ignored.borrow_mut().clear());
   for rel in list {
      apply_relationship(rel);
   }
   let blocked = BLOCKED.with(|blocked| blocked.borrow().clone());
   let ignored = IGNORED.with(|ignored| ignored.borrow().clone());
   let _ = storage::set(
      CACHE_KEY,
      &json!({ "blocked": blocked, "ignored": ignored }).to_string(),
   );
}

fn read_cache() {
   let Some(cached) = storage::get(CACHE_KEY) else {
      return;
   };
   let Ok(cached) = serde_json::from_str::<Json>(&cached) else {
      return;
   };
   if let Some(blocked) = cached.get("blocked").and_then(Json::as_array) {
      for id in blocked {
         if let Some(id) = id.as_str() {
            BLOCKED.with(|blocked_set| blocked_set.borrow_mut().push(id.to_owned()));
         }
      }
   }
   if let Some(ignored) = cached.get("ignored").and_then(Json::as_array) {
      for id in ignored {
         if let Some(id) = id.as_str() {
            IGNORED.with(|ignored_set| ignored_set.borrow_mut().push(id.to_owned()));
         }
      }
   }
}

async fn load_relationships() -> Result<(), String> {
   let response = sunbird::plugin::discord::get("/users/@me/relationships".to_owned())
      .await
      .map_err(|err| format!("{err:?}"))?;
   if !(200..300).contains(&response.status) {
      return Err(format!("relationships HTTP {}", response.status));
   }
   let Ok(data) = serde_json::from_str::<Json>(&response.body) else {
      return Err("relationships JSON".to_owned());
   };
   if let Some(list) = data.as_array() {
      replace_from_list(list);
   }
   Ok(())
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

fn visible(list: &[Json]) -> Vec<Json> {
   list
      .iter()
      .filter(|message| !should_hide(author_id(message).as_deref()))
      .cloned()
      .collect()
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
            .and_then(|id| {
               match id {
                  Json::String(id) => Some(id.clone()),
                  Json::Number(id) => Some(id.to_string()),
                  _ => None,
               }
            })
      } else {
         raw.first()
            .and_then(|message| message.get("id"))
            .and_then(|id| {
               match id {
                  Json::String(id) => Some(id.clone()),
                  Json::Number(id) => Some(id.to_string()),
                  _ => None,
               }
            })
      };
      let Some(anchor) = anchor else {
         return None;
      };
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
      let Some(more) = more.as_array() else {
         return None;
      };
      raw = more.clone();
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
      read_cache();
      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let mut hooks = Vec::new();
      hooks
         .push(intercept(0, Event::MessageCreate, all.clone()).map_err(|err| format!("{err:?}"))?);
      hooks
         .push(intercept(1, Event::MessageUpdate, all.clone()).map_err(|err| format!("{err:?}"))?);
      for (tag, name) in [
         (2, "RELATIONSHIP_ADD"),
         (3, "RELATIONSHIP_UPDATE"),
         (4, "RELATIONSHIP_REMOVE"),
      ] {
         hooks.push(intercept_raw(tag, name, all.clone()).map_err(|err| format!("{err:?}"))?);
      }
      HOOKS.set(hooks);
      let mut interceptors = Vec::new();
      interceptors.push(intercept_responses(5, &Route {
         method:   Some(Method::Get),
         prefix:   Some("/users/@me/relationships".to_owned()),
         suffix:   None,
         contains: None,
      }));
      interceptors.push(intercept_responses(6, &Route {
         method:   Some(Method::Get),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      }));
      INTERCEPTORS.set(interceptors);
      if load_relationships().await.is_err() {
         RETRY.set(true);
      }
      Ok(())
   }

   fn rewrite(tag: u32, payload: &Payload) -> rewrite_handler::Verdict {
      let raw = payload.raw_json();
      let Ok(json) = serde_json::from_str::<Json>(&raw) else {
         return rewrite_handler::Verdict::Keep;
      };
      match tag {
         0 | 1 => {
            if should_hide(author_id(&json).as_deref()) {
               rewrite_handler::Verdict::Drop
            } else {
               rewrite_handler::Verdict::Keep
            }
         },
         2 | 3 => {
            apply_relationship(&json);
            rewrite_handler::Verdict::Keep
         },
         4 => {
            remove_relationship(&json);
            rewrite_handler::Verdict::Keep
         },
         _ => rewrite_handler::Verdict::Keep,
      }
   }

   async fn discord_rewrite_response(
      tag: u32,
      request: Request,
      response: Response,
   ) -> Option<Response> {
      if tag == 5 {
         if !(200..300).contains(&response.status) {
            return None;
         }
         let Ok(data) = serde_json::from_str::<Json>(&response.body) else {
            return None;
         };
         if let Some(list) = data.as_array() {
            replace_from_list(list);
         }
         return None;
      }
      if tag != 6 {
         return None;
      }
      if RETRY.with(|retry| {
         let mut retry = retry.borrow_mut();
         let was = *retry;
         *retry = false;
         was
      }) {
         let _ = load_relationships().await;
      }
      if !(200..300).contains(&response.status) {
         return None;
      }
      let Ok(list) = serde_json::from_str::<Json>(&response.body) else {
         return None;
      };
      let Some(list) = list.as_array() else {
         return None;
      };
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
            status: response.status,
            body:   json!(visible(&page)).to_string(),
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
         status: response.status,
         body:   json!(filled).to_string(),
      })
   }
}
