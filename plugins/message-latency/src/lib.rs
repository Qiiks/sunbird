use std::cell::RefCell;

use exports::sunbird::plugin::rewrite_handler;
use serde_json::Value as Json;
use sunbird::plugin::{
   gateway::{
      Event,
      Filter,
      Payload,
      Subscription,
   },
   rewrite::{
      intercept,
      set_content,
   },
   settings::{
      self,
      Kind,
      Spec,
      Value,
   },
};

sunbird_sdk::plugin! {
   plugin: MessageLatency,
   grants: [rewrite],
   description: "Flags messages with high send latency",
   version: "0.2.0",
   author: "amaanq",
}

const DISCORD_EPOCH: u64 = 1_420_070_400_000;
const DAY: u64 = 86_400_000;

thread_local! {
   static HOOK: RefCell<Option<Subscription>> = const { RefCell::new(None) };
}

fn sent_at(snowflake: u64) -> u64 {
   (snowflake >> 22) + DISCORD_EPOCH
}

fn digits(text: &str) -> bool {
   text.len() >= 17 && text.len() <= 20 && text.chars().all(|c| c.is_ascii_digit())
}

struct Message<'a>(&'a Json);

impl Message<'_> {
   fn bot(&self) -> bool {
      self
         .0
         .get("author")
         .and_then(|author| author.get("bot"))
         .and_then(Json::as_bool)
         .unwrap_or(false)
   }

   fn snowflake(&self, value: &Json) -> Option<u64> {
      match value {
         Json::String(text) if digits(text) => text.parse().ok(),
         Json::Number(number) => {
            let text = number.to_string();
            if digits(&text) {
               text.parse().ok()
            } else {
               None
            }
         },
         _ => None,
      }
   }

   fn id(&self) -> Option<u64> {
      self.0.get("id").and_then(|id| self.snowflake(id))
   }

   fn nonce(&self) -> Option<u64> {
      self.0.get("nonce").and_then(|nonce| self.snowflake(nonce))
   }

   fn delay(&self) -> Option<u64> {
      let id = self.id()?;
      let nonce = self.nonce()?;
      Some(sent_at(id).saturating_sub(sent_at(nonce)))
   }
}

struct MessageLatency;

impl Plugin for MessageLatency {
   async fn init() -> Result<(), String> {
      settings::define(&[
         Spec {
            key:         "threshold".to_owned(),
            title:       "Threshold".to_owned(),
            description: Some("Seconds a message must take to get marked".to_owned()),
            kind:        Kind::Number(2.0),
         },
         Spec {
            key:         "showBots".to_owned(),
            title:       "Mark bots".to_owned(),
            description: Some("Also mark messages sent by bots".to_owned()),
            kind:        Kind::Switch(false),
         },
      ]);
      let hook = intercept(0, Event::MessageCreate, Filter {
         channel: None,
         guild:   None,
         author:  None,
      })?;
      HOOK.set(Some(hook));
      Ok(())
   }

   fn rewrite(_tag: u32, payload: &Payload) -> rewrite_handler::Verdict {
      let threshold = match settings::get("threshold") {
         Value::Number(threshold) => threshold,
         Value::Switch(_) | Value::Text(_) | Value::None => 2.0,
      };
      let show_bots = matches!(settings::get("showBots"), Value::Switch(true));
      let raw = payload.raw_json();
      let Ok(json) = serde_json::from_str::<Json>(&raw) else {
         return rewrite_handler::Verdict::Keep;
      };
      let json = Message(&json);
      if !show_bots && json.bot() {
         return rewrite_handler::Verdict::Keep;
      }
      let Some(delay) = json.delay() else {
         return rewrite_handler::Verdict::Keep;
      };
      if delay < threshold as u64 * 1000 || delay > DAY {
         return rewrite_handler::Verdict::Keep;
      }
      let Some(content) = payload.content() else {
         return rewrite_handler::Verdict::Keep;
      };
      let marked = format!("{content}\n-# took {:.1}s to send", delay as f64 / 1000.0);
      let _ = set_content(payload, &marked);
      rewrite_handler::Verdict::Keep
   }
}
