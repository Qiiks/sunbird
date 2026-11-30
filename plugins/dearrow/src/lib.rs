use std::{
   cell::RefCell,
   collections::HashMap,
};

use serde::{
   Deserialize,
   Serialize,
};
use serde_json::{
   Map,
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
   titles:     Vec<CrowdTitle>,
   thumbnails: Vec<CrowdThumbnail>,
}

#[derive(Deserialize)]
struct CrowdTitle {
   title:    String,
   original: bool,
   votes:    i64,
   locked:   bool,
}

impl CrowdTitle {
   fn trusted(&self) -> bool {
      !self.original && (self.votes >= 0 || self.locked)
   }
}

#[derive(Deserialize)]
struct CrowdThumbnail {
   timestamp: Option<i64>,
   original:  bool,
   votes:     i64,
   locked:    bool,
}

impl CrowdThumbnail {
   fn trusted(&self) -> bool {
      !self.original && (self.votes >= 0 || self.locked)
   }

   fn url(&self, video_id: &VideoId) -> Option<String> {
      let timestamp = self.timestamp?;
      Some(format!(
         "https://dearrow-thumb.ajay.app/api/v1/getThumbnail?videoID={}&time={timestamp}",
         video_id.0
      ))
   }
}

impl Branding {
   fn trusted_title(&self) -> Option<&CrowdTitle> {
      self.titles.iter().find(|entry| entry.trusted())
   }

   fn trusted_thumbnail(&self) -> Option<&CrowdThumbnail> {
      self.thumbnails.iter().find(|entry| entry.trusted())
   }
}

#[derive(Default, Clone)]
struct Replacement {
   title:     Option<String>,
   thumbnail: Option<String>,
}

#[derive(Clone, PartialEq, Eq, Hash)]
struct VideoId(String);

impl VideoId {
   fn from_url(url: &str) -> Option<Self> {
      let lower = url.to_ascii_lowercase();
      let (after, watch) = if let Some(at) = lower.find("youtube.com/watch") {
         (at + "youtube.com/watch".len(), true)
      } else if let Some(at) = lower.find("youtube.com/shorts/") {
         (at + "youtube.com/shorts/".len(), false)
      } else {
         let at = lower.find("youtu.be/")?;
         (at + "youtu.be/".len(), false)
      };
      let rest = url.get(after..)?;
      let id = if watch {
         let query = rest.strip_prefix('?').unwrap_or(rest);
         let at = query.find("v=")?;
         let rest = &query[at + 2..];
         let end = rest.find(['&', '?', '#', '/']).unwrap_or(rest.len());
         &rest[..end]
      } else {
         let end = rest.find(['?', '#', '/']).unwrap_or(rest.len());
         &rest[..end]
      };
      (id.len() == 11).then(|| Self(id.to_owned()))
   }
}

fn strip_gt(text: &str) -> String {
   let bytes = text.as_bytes();
   let mut out = String::with_capacity(text.len());
   let mut at = 0;
   while at < bytes.len() {
      if bytes[at] == b'>' {
         let prev = if at == 0 { b' ' } else { bytes[at - 1] };
         let next = bytes.get(at + 1).copied();
         if let Some(next) = next
            && (at == 0 || prev.is_ascii_whitespace())
            && !next.is_ascii_whitespace()
         {
            if at > 0 {
               out.push(prev as char);
            }
            out.push(next as char);
            at += 2;
            continue;
         }
      }
      out.push(bytes[at] as char);
      at += 1;
   }
   out
}

#[derive(Clone, Serialize)]
struct Message(Map<String, Value>);

impl Message {
   fn parse(raw: &str) -> Option<Message> {
      let map = serde_json::from_str::<Map<String, Value>>(raw).ok()?;
      Some(Message(map))
   }

   fn id(&self) -> Option<&str> {
      self.0.get("id")?.as_str()
   }

   fn channel_id(&self) -> Option<&str> {
      self.0.get("channel_id")?.as_str()
   }

   fn guild_id(&self) -> Option<&str> {
      self.0.get("guild_id")?.as_str()
   }

   fn embeds(&self) -> Vec<Embed> {
      let Some(Value::Array(embeds)) = self.0.get("embeds") else {
         return vec![];
      };
      embeds
         .iter()
         .filter_map(|embed| embed.as_object())
         .map(|embed| Embed(embed.clone()))
         .collect()
   }

   fn set_embeds(&mut self, embeds: Vec<Embed>) {
      self.0.insert(
         "embeds".to_owned(),
         Value::Array(
            embeds
               .into_iter()
               .map(|embed| Value::Object(embed.0))
               .collect(),
         ),
      );
   }
}

#[derive(Clone, Serialize)]
struct Embed(Map<String, Value>);

impl Embed {
   fn url(&self) -> Option<&str> {
      self.0.get("url")?.as_str()
   }

   fn title(&self) -> Option<&str> {
      self.0.get("title")?.as_str()
   }

   fn set_title(&mut self, title: &str) {
      self
         .0
         .insert("title".to_owned(), Value::String(title.to_owned()));
   }

   fn thumbnail_url(&self) -> Option<&str> {
      self.0.get("thumbnail")?.get("url")?.as_str()
   }

   fn set_thumbnail_url(&mut self, url: &str) {
      let Some(thumb) = self.0.get_mut("thumbnail") else {
         return;
      };
      let Some(thumb) = thumb.as_object_mut() else {
         return;
      };
      thumb.insert("url".to_owned(), Value::String(url.to_owned()));
      thumb.insert("proxy_url".to_owned(), Value::String(url.to_owned()));
   }
}

struct Cache(HashMap<VideoId, Replacement>);

impl Cache {
   fn get(&self, id: &VideoId) -> Option<Replacement> {
      self.0.get(id).cloned()
   }

   fn insert(&mut self, id: VideoId, replacement: Replacement) {
      if self.0.len() >= 512
         && let Some(oldest) = self.0.keys().next().cloned()
      {
         self.0.remove(&oldest);
      }
      self.0.insert(id, replacement);
   }
}

thread_local! {
   static CACHE: RefCell<Cache> = RefCell::new(Cache(HashMap::new()));
   static HOOKS: RefCell<Option<(Subscription, Subscription, Interceptor)>> = const { RefCell::new(None) };
}

type Interceptor = sunbird::plugin::discord::Interceptor;

async fn lookup(id: &VideoId) -> Replacement {
   if let Some(cached) = CACHE.with_borrow(|cache| cache.get(id)) {
      return cached;
   }
   let response = http_fetch(id).await;
   let replacement = match response {
      Ok(branding) => {
         let title = branding.trusted_title().map(|entry| strip_gt(&entry.title));
         let thumbnail = branding.trusted_thumbnail().and_then(|entry| entry.url(id));
         Replacement { title, thumbnail }
      },
      Err(err) => {
         write(Level::Warn, &format!("dearrow {}: {err}", id.0));
         Replacement::default()
      },
   };
   CACHE.with_borrow_mut(|cache| cache.insert(id.clone(), replacement.clone()));
   replacement
}

async fn http_fetch(id: &VideoId) -> Result<Branding, String> {
   let response = sunbird::plugin::http::fetch(HttpRequest {
      method:  HttpMethod::Get,
      url:     format!("https://sponsor.ajay.app/api/branding?videoID={}", id.0),
      headers: vec![],
      body:    None,
   })
   .await?;
   if response.status != 200 {
      return Ok(Branding {
         titles:     vec![],
         thumbnails: vec![],
      });
   }
   serde_json::from_slice(&response.body).map_err(|err| err.to_string())
}

async fn apply(embeds: &mut [Embed]) -> bool {
   let mut changed = false;
   for embed in embeds.iter_mut() {
      let Some(url) = embed.url() else {
         continue;
      };
      let Some(id) = VideoId::from_url(url) else {
         continue;
      };
      let replacement = lookup(&id).await;
      let titles_on = matches!(settings::get("titles"), SettingValue::Switch(true));
      let thumbnails_on = matches!(settings::get("thumbnails"), SettingValue::Switch(true));
      if let Some(title) = replacement.title.as_deref()
         && titles_on
         && embed.title() != Some(title)
      {
         embed.set_title(title);
         changed = true;
      }
      if let Some(thumbnail) = replacement.thumbnail.as_deref()
         && thumbnails_on
         && embed.thumbnail_url() != Some(thumbnail)
      {
         embed.set_thumbnail_url(thumbnail);
         changed = true;
      }
   }
   changed
}

async fn rebrand(message: &Message) {
   let Some(id) = message.id() else {
      return;
   };
   let Some(channel_id) = message.channel_id() else {
      return;
   };
   let mut embeds = message.embeds();
   if !apply(&mut embeds).await {
      return;
   }
   let mut payload = json!({
      "id": id,
      "channel_id": channel_id,
      "embeds": embeds,
   });
   if let Some(guild_id) = message.guild_id() {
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
      let create = sunbird::plugin::gateway::subscribe(0, Event::MessageCreate, all())?;
      let update = sunbird::plugin::gateway::subscribe(0, Event::MessageUpdate, all())?;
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
      let Some(message) = Message::parse(&raw) else {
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
      let Ok(raw_messages) = serde_json::from_str::<Vec<Map<String, Value>>>(&response.body) else {
         return None;
      };
      let mut messages = raw_messages.into_iter().map(Message).collect::<Vec<_>>();
      let mut any = false;
      for message in messages.iter_mut() {
         let mut embeds = message.embeds();
         if apply(&mut embeds).await {
            message.set_embeds(embeds);
            any = true;
         }
      }
      if !any {
         return None;
      }
      let body = Value::Array(
         messages
            .into_iter()
            .map(|message| Value::Object(message.0))
            .collect(),
      );
      Some(Response {
         status: 200,
         body:   body.to_string(),
      })
   }
}
