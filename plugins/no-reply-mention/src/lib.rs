use std::cell::RefCell;

use exports::sunbird::plugin::discord_write_handler;
use serde_json::{
   Map,
   Value as Json,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
};

sunbird_sdk::plugin! {
   plugin: NoReplyMention,
   grants: [discord_write],
   description: "Stops your replies from pinging the person you reply to",
   version: "0.2.0",
   author: "amaanq",
}

thread_local! {
   static HOOK: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
}

struct MessagePost(Map<String, Json>);

impl std::fmt::Display for MessagePost {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match serde_json::to_string(&self.0) {
         Ok(text) => f.write_str(&text),
         Err(_) => Err(std::fmt::Error),
      }
   }
}

impl MessagePost {
   fn without_reply_mention(&mut self) -> bool {
      let Some(reference) = self.0.get("message_reference") else {
         return false;
      };
      if reference.is_null() {
         return false;
      }
      let mentions = self
         .0
         .entry("allowed_mentions".to_owned())
         .or_insert_with(|| Json::Object(Map::new()));
      let Some(mentions) = mentions.as_object_mut() else {
         return false;
      };
      if matches!(mentions.get("replied_user"), Some(Json::Bool(false))) {
         return false;
      }
      mentions.insert("replied_user".to_owned(), Json::Bool(false));
      true
   }
}

struct NoReplyMention;

impl Plugin for NoReplyMention {
   async fn init() -> Result<(), String> {
      let hook = intercept_requests(0, &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      HOOK.set(Some(hook));
      Ok(())
   }

   fn discord_request(_tag: u32, request: Request) -> discord_write_handler::RequestVerdict {
      let Some(body) = request.body else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let Ok(json) = serde_json::from_str::<Json>(&body) else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let Json::Object(map) = json else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let mut json = MessagePost(map);
      if !json.without_reply_mention() {
         return discord_write_handler::RequestVerdict::Keep;
      }
      discord_write_handler::RequestVerdict::Body(json.to_string())
   }
}
