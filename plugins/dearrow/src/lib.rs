use std::{
   cell::RefCell,
   collections::HashMap,
};

use serde::Deserialize;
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
   gateway::{
      Event,
      Filter,
      Payload,
      Subscription,
   },
   http::{
      Method as HttpMethod,
      Request as HttpRequest,
   },
   log::{
      Level,
      write,
   },
   rewrite::enqueue,
   settings::{
      self,
      Kind,
      Spec,
      Value as SettingValue,
   },
};

sunbird_sdk::plugin! {
   plugin: Dearrow,
   grants: [rewrite, discord_write, http],
   description: "Replaces YouTube titles and thumbnails in embeds using DeArrow",
   version: "0.2.1",
   author: "amaanq",
}

#[derive(Deserialize)]
struct Branding {
   titles:     Vec<Title>,
   thumbnails: Vec<Thumbnail>,
}

#[derive(Deserialize)]
struct Title {
   title:    String,
   original: bool,
   votes:    i64,
   locked:   bool,
}

#[derive(Deserialize)]
struct Thumbnail {
   timestamp: Option<i64>,
   original:  bool,
   votes:     i64,
   locked:    bool,
}

#[derive(Default, Clone)]
struct Replacement {
   title:     Option<String>,
   thumbnail: Option<String>,
}

fn video_id(url: &str) -> Option<String> {
   let lower = url.to_ascii_lowercase();
   let (after, watch) = if let Some(at) = lower.find("youtube.com/watch") {
      (at + "youtube.com/watch".len(), true)
   } else if let Some(at) = lower.find("youtube.com/shorts/") {
      (at + "youtube.com/shorts/".len(), false)
   } else if let Some(at) = lower.find("youtu.be/") {
      (at + "youtu.be/".len(), false)
   } else {
      return None;
   };
   let rest = url.get(after..)?;
   let id = if watch {
      let query = rest.strip_prefix('?').unwrap_or(rest);
      let at = query.find("v=")?;
      let rest = &query[at + 2..];
      let end = rest
         .find(|c: char| c == '&' || c == '?' || c == '#' || c == '/')
         .unwrap_or(rest.len());
      &rest[..end]
   } else {
      let end = rest
         .find(|c: char| c == '?' || c == '#' || c == '/')
         .unwrap_or(rest.len());
      &rest[..end]
   };
   (id.len() == 11).then(|| id.to_owned())
}

fn trusted(entry: &Title) -> bool {
   !entry.original && (entry.votes >= 0 || entry.locked)
}

fn trusted_thumb(entry: &Thumbnail) -> bool {
   !entry.original && (entry.votes >= 0 || entry.locked)
}

fn strip_gt(text: &str) -> String {
   let bytes = text.as_bytes();
   let mut out = String::with_capacity(text.len());
   let mut at = 0;
   while at < bytes.len() {
      if bytes[at] == b'>' {
         let prev = if at == 0 { b' ' } else { bytes[at - 1] };
         let next = bytes.get(at + 1).copied();
         if (at == 0 || prev.is_ascii_whitespace())
            && next.is_some_and(|next| !next.is_ascii_whitespace())
         {
            if at > 0 {
               out.push(prev as char);
            }
            out.push(next.unwrap() as char);
            at += 2;
            continue;
         }
      }
      out.push(bytes[at] as char);
      at += 1;
   }
   out
}

thread_local! {
   static CACHE: RefCell<HashMap<String, Replacement>> = RefCell::new(HashMap::new());
   static HOOKS: RefCell<Option<(Subscription, Subscription, Interceptor)>> = const { RefCell::new(None) };
}

type Interceptor = sunbird::plugin::discord::Interceptor;

async fn lookup(id: &str) -> Replacement {
   if let Some(cached) = CACHE.with_borrow(|cache| cache.get(id).cloned()) {
      return cached;
   }
   let response = http_fetch(id).await;
   let replacement = match response {
      Ok(branding) => {
         let title = branding
            .titles
            .iter()
            .find(|entry| trusted(entry))
            .map(|entry| strip_gt(&entry.title));
         let thumbnail = branding
            .thumbnails
            .iter()
            .find(|entry| trusted_thumb(entry))
            .and_then(|entry| {
               entry.timestamp.map(|timestamp| {
                  format!(
                     "https://dearrow-thumb.ajay.app/api/v1/getThumbnail?videoID={id}&time={timestamp}"
                  )
               })
            });
         Replacement { title, thumbnail }
      },
      Err(err) => {
         write(Level::Warn, &format!("dearrow {id}: {err}"));
         Replacement::default()
      },
   };
   CACHE.with_borrow_mut(|cache| {
      if cache.len() >= 512 {
         if let Some(oldest) = cache.keys().next().cloned() {
            cache.remove(&oldest);
         }
      }
      cache.insert(id.to_owned(), replacement.clone());
   });
   replacement
}

async fn http_fetch(id: &str) -> Result<Branding, String> {
   let response = sunbird::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     format!("https://sponsor.ajay.app/api/branding?videoID={id}"),
      headers: vec![],
      body:    None,
   })
   .await
   .map_err(|err| format!("{err:?}"))?;
   if response.status != 200 {
      return Ok(Branding {
         titles:     vec![],
         thumbnails: vec![],
      });
   }
   serde_json::from_slice(&response.body).map_err(|err| err.to_string())
}

async fn apply(embeds: &mut Vec<Value>) -> bool {
   let mut changed = false;
   for embed in embeds.iter_mut() {
      let Some(url) = embed.get("url").and_then(Value::as_str) else {
         continue;
      };
      let Some(id) = video_id(url) else {
         continue;
      };
      let Replacement { title, thumbnail } = lookup(&id).await;
      let titles = settings::get("titles");
      let thumbnails = settings::get("thumbnails");
      let titles_on = matches!(titles, SettingValue::Switch(true));
      let thumbnails_on = matches!(thumbnails, SettingValue::Switch(true));
      if let Some(title) = title.filter(|_| titles_on) {
         if embed.get("title").and_then(Value::as_str) != Some(title.as_str()) {
            embed["title"] = Value::String(title);
            changed = true;
         }
      }
      if let Some(thumbnail) = thumbnail.filter(|_| thumbnails_on) {
         if let Some(thumb) = embed.get_mut("thumbnail") {
            if thumb.get("url").and_then(Value::as_str) != Some(thumbnail.as_str()) {
               let mut new_thumb = thumb.clone();
               new_thumb["url"] = Value::String(thumbnail.clone());
               new_thumb["proxy_url"] = Value::String(thumbnail);
               *thumb = new_thumb;
               changed = true;
            }
         }
      }
   }
   changed
}

async fn rebrand(message: &Value) {
   let Some(embeds) = message.get("embeds").and_then(Value::as_array).cloned() else {
      return;
   };
   let mut embeds = embeds;
   if !apply(&mut embeds).await {
      return;
   }
   let Some(id) = message.get("id").and_then(Value::as_str) else {
      return;
   };
   let Some(channel_id) = message.get("channel_id").and_then(Value::as_str) else {
      return;
   };
   let mut payload = json!({
      "id": id,
      "channel_id": channel_id,
      "embeds": embeds,
   });
   if let Some(guild_id) = message.get("guild_id").and_then(Value::as_str) {
      payload["guild_id"] = Value::String(guild_id.to_owned());
   }
   let _ = enqueue(Event::MessageUpdate, &payload.to_string());
}

struct Dearrow;

impl Plugin for Dearrow {
   async fn init() -> Result<(), String> {
      settings::define(&[
         Spec {
            key:         "titles".to_owned(),
            title:       "Replace titles".to_owned(),
            description: Some("Use crowdsourced titles from DeArrow".to_owned()),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "thumbnails".to_owned(),
            title:       "Replace thumbnails".to_owned(),
            description: Some("Use crowdsourced thumbnails from DeArrow".to_owned()),
            kind:        Kind::Switch(true),
         },
      ]);
      let all = || {
         Filter {
            channel: None,
            guild:   None,
            author:  None,
         }
      };
      let create = sunbird::plugin::gateway::subscribe(0, Event::MessageCreate, all())
         .map_err(|err| format!("{err:?}"))?;
      let update = sunbird::plugin::gateway::subscribe(0, Event::MessageUpdate, all())
         .map_err(|err| format!("{err:?}"))?;
      let interceptor = intercept_responses(0, &Route {
         method:   Some(Method::Get),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      HOOKS.set(Some((create, update, interceptor)));
      Ok(())
   }

   async fn gateway_event(_tag: u32, payload: &Payload) {
      let raw = payload.raw_json();
      let Ok(message) = serde_json::from_str::<Value>(&raw) else {
         return;
      };
      rebrand(&message).await;
   }

   async fn discord_rewrite_response(
      _tag: u32,
      _request: DiscordRequest,
      response: Response,
   ) -> Option<Response> {
      if response.status != 200
         || !(response.body.contains("youtu.be") || response.body.contains("youtube"))
      {
         return None;
      }
      let Ok(mut messages) = serde_json::from_str::<Vec<Value>>(&response.body) else {
         return None;
      };
      let mut any = false;
      for message in messages.iter_mut() {
         let Some(embeds) = message.get_mut("embeds").and_then(Value::as_array_mut) else {
            continue;
         };
         if apply(embeds).await {
            any = true;
         }
      }
      if !any {
         return None;
      }
      Some(Response {
         status: 200,
         body:   serde_json::to_string(&messages).unwrap_or_default(),
      })
   }
}
