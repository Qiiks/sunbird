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
      })
      .map_err(|err| format!("{err:?}"))?;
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
      let bot = json
         .get("author")
         .and_then(|author| author.get("bot"))
         .and_then(Json::as_bool)
         .unwrap_or(false);
      if !show_bots && bot {
         return rewrite_handler::Verdict::Keep;
      }
      let nonce = json.get("nonce").and_then(|nonce| {
         match nonce {
            Json::String(nonce) => Some(nonce.clone()),
            Json::Number(nonce) => Some(nonce.to_string()),
            _ => None,
         }
      });
      let Some(nonce) = nonce else {
         return rewrite_handler::Verdict::Keep;
      };
      let id = json.get("id").and_then(|id| {
         match id {
            Json::String(id) => Some(id.clone()),
            Json::Number(id) => Some(id.to_string()),
            _ => None,
         }
      });
      let Some(id) = id else {
         return rewrite_handler::Verdict::Keep;
      };
      if !digits(&nonce) || !digits(&id) {
         return rewrite_handler::Verdict::Keep;
      }
      let Ok(id) = id.parse::<u64>() else {
         return rewrite_handler::Verdict::Keep;
      };
      let Ok(nonce) = nonce.parse::<u64>() else {
         return rewrite_handler::Verdict::Keep;
      };
      let delay = sent_at(id).saturating_sub(sent_at(nonce));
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
