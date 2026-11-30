use std::cell::RefCell;

use exports::sunbird::plugin::discord_write_handler;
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

const TAG: u32 = 0;

thread_local! {
   static HOOK: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
}

struct NoReplyMention;

impl Plugin for NoReplyMention {
   async fn init() -> Result<(), String> {
      let hook = intercept_requests(TAG, &Route {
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
      let Ok(mut json) = serde_json::from_str::<serde_json::Value>(&body) else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      if !json.get("message_reference").is_some_and(|r| !r.is_null()) {
         return discord_write_handler::RequestVerdict::Keep;
      }
      let mut mentions = json
         .get("allowed_mentions")
         .cloned()
         .unwrap_or(serde_json::Value::Object(Default::default()));
      if matches!(
         mentions.get("replied_user"),
         Some(serde_json::Value::Bool(false))
      ) {
         return discord_write_handler::RequestVerdict::Keep;
      }
      let Some(obj) = mentions.as_object_mut() else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      obj.insert("replied_user".to_owned(), serde_json::Value::Bool(false));
      json["allowed_mentions"] = mentions;
      discord_write_handler::RequestVerdict::Body(json.to_string())
   }
}
