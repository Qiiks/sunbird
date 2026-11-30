use std::{
   cell::RefCell,
   collections::HashSet,
   fmt,
};

use exports::sunbird::plugin::rewrite_handler;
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
      subscribe,
      subscribe_raw,
   },
   host::current_user,
   log::{
      Level,
      write,
   },
   rewrite::intercept,
   settings::{
      self,
      Kind,
      Spec,
      Value,
   },
   stores::sql,
};

sunbird_sdk::plugin! {
   plugin: BlurNsfw,
   grants: [rewrite, discord_write],
   description: "Blurs images, videos, and GIFs in NSFW channels until clicked",
   version: "0.3.0",
   author: "toxin.zero",
   tags: Hook,
}

#[derive(Clone, Copy, sunbird_sdk::Tag)]
enum Hook {
   MessageCreate,
   MessageUpdate,
   Ready,
   GuildCreate,
   ChannelCreate,
   ChannelUpdate,
   ChannelMessagesGet,
   ChannelMessagesPost,
   ChannelPinsGet,
   ChannelMessagesSearchGet,
   GuildMessagesSearchGet,
   MessagePatch,
}

const IS_SPOILER: u64 = 1 << 3;

thread_local! {
   static STATE: RefCell<State> = RefCell::new(State::new());
   static HOOKS: RefCell<Vec<Subscription>> = const { RefCell::new(Vec::new()) };
   static RESPONSES: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
}

#[derive(Clone, PartialEq, Eq)]
struct Snowflake(String);

impl Snowflake {
   fn parse(value: &serde_json::Value) -> Option<Snowflake> {
      let text = match value {
         serde_json::Value::String(text) => text.clone(),
         serde_json::Value::Number(number) => number.to_string(),
         _ => return None,
      };
      let text = text.split(':').next_back().unwrap_or("").to_owned();
      if text.is_empty() || !text.chars().all(|c| c.is_ascii_digit()) {
         return None;
      }
      let trimmed = text.trim_start_matches('0');
      Some(Snowflake(if trimmed.is_empty() {
         "0".to_owned()
      } else {
         trimmed.to_owned()
      }))
   }
}

impl fmt::Display for Snowflake {
   fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
      f.write_str(&self.0)
   }
}

struct State {
   nsfw:    HashSet<String>,
   self_id: Option<u64>,
}

impl State {
   fn new() -> State {
      State {
         nsfw:    HashSet::new(),
         self_id: None,
      }
   }

   fn record(&mut self, channel: &serde_json::Value) {
      let Some(key) = channel.get("id").and_then(Snowflake::parse) else {
         return;
      };
      match channel.get("nsfw") {
         Some(serde_json::Value::Bool(true)) => {
            self.nsfw.insert(key.0);
         },
         Some(serde_json::Value::Bool(false)) => {
            self.nsfw.remove(&key.0);
         },
         _ => {},
      }
   }

   fn contains(&self, key: &Snowflake) -> bool {
      self.nsfw.contains(&key.0)
   }
}

fn str_of(value: &serde_json::Value) -> &str {
   value.as_str().unwrap_or("")
}

fn ext_after_dot(url: &str, exts: &[&str]) -> bool {
   let lower = url.to_ascii_lowercase();
   let Some(dot) = lower.rfind('.') else {
      return false;
   };
   let rest = &lower[dot + 1..];
   for ext in exts {
      if rest == *ext {
         return true;
      }
      if let Some(after) = rest.strip_prefix(ext)
         && (after.is_empty() || after.starts_with('?') || after.starts_with('#'))
      {
         return true;
      }
   }
   false
}

struct Media<'a>(&'a serde_json::Value);

impl Media<'_> {
   fn urls(&self) -> Vec<String> {
      let mut out = Vec::new();
      if let Some(url) = self.0.get("url").and_then(|v| v.as_str())
         && !url.is_empty()
      {
         out.push(url.to_owned());
      }
      if let Some(url) = self.0.get("proxy_url").and_then(|v| v.as_str())
         && !url.is_empty()
      {
         out.push(url.to_owned());
      }
      if let Some(filename) = self.0.get("filename").and_then(|v| v.as_str())
         && !filename.is_empty()
      {
         out.push(filename.to_owned());
      }
      for key in ["image", "video", "thumbnail"] {
         if let Some(nested) = self.0.get(key).filter(|v| v.is_object()) {
            if let Some(url) = nested.get("url").and_then(|v| v.as_str())
               && !url.is_empty()
            {
               out.push(url.to_owned());
            }
            if let Some(url) = nested.get("proxy_url").and_then(|v| v.as_str())
               && !url.is_empty()
            {
               out.push(url.to_owned());
            }
         }
      }
      out
   }

   fn is_gif(&self) -> bool {
      if str_of(
         self
            .0
            .get("content_type")
            .unwrap_or(&serde_json::Value::Null),
      )
      .eq_ignore_ascii_case("image/gif")
      {
         return true;
      }
      let media_type =
         str_of(self.0.get("type").unwrap_or(&serde_json::Value::Null)).to_ascii_lowercase();
      if media_type == "gif" || media_type == "gifv" {
         return true;
      }
      self.urls().iter().any(|url| {
         let lower = url.to_ascii_lowercase();
         ext_after_dot(url, &["gif", "gifv"])
            || lower.contains("tenor.com/")
            || lower.contains("giphy.com/")
            || lower.contains("klipy.com/")
      })
   }

   fn is_kind(&self, kind: &str) -> bool {
      str_of(
         self
            .0
            .get("content_type")
            .unwrap_or(&serde_json::Value::Null),
      )
      .to_ascii_lowercase()
      .starts_with(&format!("{kind}/"))
   }
}

fn setting_on(key: &str) -> bool {
   matches!(settings::get(key), Value::Switch(true))
}

fn spoiler_attachment(attachment: &mut serde_json::Value) -> bool {
   let flags = attachment
      .get("flags")
      .and_then(|f| f.as_u64())
      .unwrap_or(0);
   if flags & IS_SPOILER != 0 {
      return false;
   }
   if let Some(obj) = attachment.as_object_mut() {
      obj.insert(
         "flags".to_owned(),
         serde_json::Value::from(flags | IS_SPOILER),
      );
      return true;
   }
   false
}

fn spoiler_link(message: &mut serde_json::Value, url: &str) -> bool {
   let content = str_of(message.get("content").unwrap_or(&serde_json::Value::Null)).to_owned();
   if url.is_empty() || !content.contains(url) || content.contains(&format!("|| {url} ||")) {
      return false;
   }
   let new = content
      .split(url)
      .collect::<Vec<_>>()
      .join(&format!("|| {url} ||"));
   if let Some(obj) = message.as_object_mut() {
      obj.insert("content".to_owned(), serde_json::Value::String(new));
      return true;
   }
   false
}

fn conceal(message: &mut serde_json::Value) -> bool {
   if setting_on("ignoreOwnMessages") {
      let self_id = STATE.with_borrow(|state| state.self_id);
      if let Some(self_id) = self_id
         && let Some(author) = message.get("author").filter(|a| a.is_object())
         && let Some(author_id) = author.get("id").and_then(Snowflake::parse)
         && author_id.0 == self_id.to_string()
      {
         return false;
      }
   }
   let mut changed = false;
   if let Some(attachments) = message
      .get_mut("attachments")
      .and_then(|a| a.as_array_mut())
   {
      for attachment in attachments {
         if !attachment.is_object() {
            continue;
         }
         let media = Media(attachment);
         let hide = if media.is_gif() {
            setting_on("blurGifs")
         } else {
            (setting_on("blurImages") && media.is_kind("image"))
               || (setting_on("blurVideos") && media.is_kind("video"))
         };
         if hide && spoiler_attachment(attachment) {
            changed = true;
         }
      }
   }
   let mut embed_links = Vec::new();
   if let Some(embeds) = message.get("embeds").and_then(|e| e.as_array()) {
      for embed in embeds {
         if !embed.is_object() {
            continue;
         }
         let media = Media(embed);
         let video = embed
            .get("video")
            .filter(|v| v.is_object())
            .is_some_and(|v| !Media(v).urls().is_empty());
         let image = ["image", "thumbnail"].iter().any(|key| {
            embed
               .get(*key)
               .filter(|v| v.is_object())
               .is_some_and(|v| !Media(v).urls().is_empty())
         });
         let embed_url = str_of(embed.get("url").unwrap_or(&serde_json::Value::Null)).to_owned();
         let hide = if media.is_gif() {
            setting_on("blurGifs")
         } else {
            (setting_on("blurVideos")
               && (str_of(embed.get("type").unwrap_or(&serde_json::Value::Null)) == "video"
                  || video
                  || ext_after_dot(&embed_url, &["mp4", "mov", "webm", "mkv", "m4v", "avi"])))
               || (setting_on("blurImages") && image)
         };
         if hide {
            embed_links.push(embed_url);
         }
      }
   }
   for embed_url in embed_links {
      if spoiler_link(message, &embed_url) {
         changed = true;
      }
   }
   if let Some(snapshots) = message
      .get_mut("message_snapshots")
      .and_then(|s| s.as_array_mut())
   {
      for snapshot in snapshots {
         if let Some(inner) = snapshot.get_mut("message").filter(|m| m.is_object())
            && conceal(inner)
         {
            changed = true;
         }
      }
   }
   changed
}

fn apply(message: &mut serde_json::Value) -> bool {
   if !message.is_object() {
      return false;
   }
   let Some(channel) = message.get("channel_id").and_then(Snowflake::parse) else {
      return false;
   };
   if !STATE.with_borrow(|state| state.contains(&channel)) {
      return false;
   }
   let replied = message
      .get_mut("referenced_message")
      .filter(|r| r.is_object())
      .is_some_and(conceal);
   conceal(message) || replied
}

struct BlurNsfw;

impl Plugin for BlurNsfw {
   async fn init() -> Result<(), String> {
      settings::define(&[
         Spec {
            key:         "blurImages".to_owned(),
            title:       "Blur images".to_owned(),
            description: Some(
               "Conceal images and image link previews in NSFW channels until revealed".to_owned(),
            ),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "blurVideos".to_owned(),
            title:       "Blur videos".to_owned(),
            description: Some(
               "Conceal videos and video link previews in NSFW channels until revealed".to_owned(),
            ),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "blurGifs".to_owned(),
            title:       "Blur GIFs".to_owned(),
            description: Some(
               "Conceal GIF files and GIF embeds in NSFW channels until revealed".to_owned(),
            ),
            kind:        Kind::Switch(true),
         },
         Spec {
            key:         "ignoreOwnMessages".to_owned(),
            title:       "Ignore your own messages".to_owned(),
            description: Some("Do not conceal media sent by your own account".to_owned()),
            kind:        Kind::Switch(false),
         },
      ]);

      STATE.with_borrow_mut(|state| {
         state.self_id = current_user();
      });

      let all = Filter {
         channel: None,
         guild:   None,
         author:  None,
      };
      let hooks = vec![
         intercept(Hook::MessageCreate.into(), Event::MessageCreate, all)?,
         intercept(Hook::MessageUpdate.into(), Event::MessageUpdate, all)?,
         subscribe(Hook::Ready.into(), Event::Ready, all)?,
         subscribe(Hook::GuildCreate.into(), Event::GuildCreate, all)?,
         subscribe_raw(Hook::ChannelCreate.into(), "channelCreate", all)?,
         subscribe_raw(Hook::ChannelUpdate.into(), "channelUpdate", all)?,
      ];
      HOOKS.set(hooks);

      let r10 = intercept_responses(Hook::ChannelMessagesGet.into(), &Route {
         method:   Some(Method::Get),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      let r11 = intercept_responses(Hook::ChannelMessagesPost.into(), &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      let r12 = intercept_responses(Hook::ChannelPinsGet.into(), &Route {
         method:   Some(Method::Get),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/pins".to_owned()),
         contains: None,
      });
      let r13 = intercept_responses(Hook::ChannelMessagesSearchGet.into(), &Route {
         method:   Some(Method::Get),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages/search".to_owned()),
         contains: None,
      });
      let r14 = intercept_responses(Hook::GuildMessagesSearchGet.into(), &Route {
         method:   Some(Method::Get),
         prefix:   Some("/guilds/".to_owned()),
         suffix:   Some("/messages/search".to_owned()),
         contains: None,
      });
      let r15 = intercept_responses(Hook::MessagePatch.into(), &Route {
         method:   Some(Method::Patch),
         prefix:   Some("/channels/".to_owned()),
         suffix:   None,
         contains: Some("/messages/".to_owned()),
      });

      RESPONSES.set(vec![r10, r11, r12, r13, r14, r15]);

      // The channel cache is read once at startup; the hooks read the set
      // synchronously.
      match sql(
         "SELECT k FROM channels WHERE json_extract(CAST(v AS TEXT), '$.nsfw') = 1".to_owned(),
         Vec::new(),
      )
      .await
      {
         Ok(rows) => {
            if let Ok(rows) = serde_json::from_str::<Vec<serde_json::Value>>(&rows) {
               for row in rows {
                  if let Some(key) = row.get("k").and_then(Snowflake::parse) {
                     STATE.with_borrow_mut(|state| {
                        state.nsfw.insert(key.0);
                     });
                  }
               }
            }
         },
         Err(err) => write(Level::Warn, &format!("reading the channel cache: {err}")),
      }
      Ok(())
   }

   fn rewrite(_tag: Hook, payload: &Payload) -> rewrite_handler::Verdict {
      let Ok(mut message) = serde_json::from_str::<serde_json::Value>(&payload.raw_json()) else {
         return rewrite_handler::Verdict::Keep;
      };
      if apply(&mut message) {
         let _ = sunbird::plugin::rewrite::set_raw_json(payload, &message.to_string());
      }
      rewrite_handler::Verdict::Keep
   }

   async fn gateway_event(tag: Hook, payload: &Payload) {
      let Ok(json) = serde_json::from_str::<serde_json::Value>(&payload.raw_json()) else {
         return;
      };
      match tag {
         Hook::Ready => {
            if let Some(guilds) = json.get("guilds").and_then(|g| g.as_array()) {
               for guild in guilds {
                  if let Some(channels) = guild.get("channels").and_then(|c| c.as_array()) {
                     for channel in channels {
                        STATE.with_borrow_mut(|state| state.record(channel));
                     }
                  }
               }
            }
            if let Some(private) = json.get("private_channels").and_then(|c| c.as_array()) {
               for channel in private {
                  STATE.with_borrow_mut(|state| state.record(channel));
               }
            }
         },
         Hook::GuildCreate => {
            if let Some(channels) = json.get("channels").and_then(|c| c.as_array()) {
               for channel in channels {
                  STATE.with_borrow_mut(|state| state.record(channel));
               }
            }
         },
         Hook::ChannelCreate | Hook::ChannelUpdate => {
            STATE.with_borrow_mut(|state| state.record(&json));
         },
         _ => {},
      }
   }

   async fn discord_rewrite_response(
      _tag: Hook,
      _request: Request,
      response: Response,
   ) -> Option<Response> {
      if !(200..300).contains(&response.status) {
         return None;
      }
      let Ok(mut data) = serde_json::from_str::<serde_json::Value>(&response.body) else {
         return None;
      };
      let mut changed = false;
      let mut visit = |message: &mut serde_json::Value| changed |= apply(message);
      if let Some(list) = data.as_array_mut() {
         list.iter_mut().for_each(&mut visit);
      } else if let Some(list) = data.get_mut("messages").and_then(|m| m.as_array_mut()) {
         for message in list {
            match message.as_array_mut() {
               Some(inner) => inner.iter_mut().for_each(&mut visit),
               None => visit(message),
            }
         }
      // Pins come as `{ items: [{ message }] }`.
      } else if let Some(items) = data.get_mut("items").and_then(|i| i.as_array_mut()) {
         for item in items {
            if let Some(message) = item.get_mut("message") {
               visit(message);
            }
         }
      } else {
         visit(&mut data);
      }
      if !changed {
         return None;
      }
      let body = data.to_string();
      Some(Response {
         status: response.status,
         body,
      })
   }
}
