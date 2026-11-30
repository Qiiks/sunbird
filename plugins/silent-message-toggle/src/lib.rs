use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::{
   discord_write_handler,
   messages_handler,
};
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
   messages::{
      SendHook,
      hook_send,
   },
   settings::{
      self,
      Kind,
      Spec,
      Value,
   },
   types::Place,
};

sunbird_sdk::plugin! {
   plugin: SilentMessageToggle,
   grants: [discord_write, messages],
   description: "Sends messages without notifying anyone, always or when they start with a prefix",
   version: "1.1.0",
   author: "Lil Poop",
}

const SUPPRESS_NOTIFICATIONS: u64 = 1 << 12;

thread_local! {
   static NEXT_SILENT: Cell<bool> = const { Cell::new(false) };
   static HOOKS: RefCell<Vec<Interceptor>> = const { RefCell::new(Vec::new()) };
   static SEND: RefCell<Option<SendHook>> = const { RefCell::new(None) };
}

struct Toggle;

impl Toggle {
   fn new() -> Self {
      Self
   }

   fn prefix(&self) -> String {
      match settings::get("prefix") {
         Value::Text(text) => text,
         _ => String::new(),
      }
   }

   fn strip_prefix(&self, text: &str) -> Option<String> {
      let prefix = self.prefix();
      if prefix.is_empty() || !text.starts_with(&prefix) {
         return None;
      }
      let rest = text[prefix.len()..].to_owned();
      if rest.trim().is_empty() {
         return None;
      }
      NEXT_SILENT.with(|cell| cell.set(true));
      Some(rest)
   }

   fn silent(&self) -> bool {
      let always = matches!(settings::get("always"), Value::Switch(true));
      always || NEXT_SILENT.with(|cell| cell.replace(false))
   }
}

struct MessageBody(Map<String, Json>);

impl std::fmt::Display for MessageBody {
   fn fmt(&self, f: &mut std::fmt::Formatter<'_>) -> std::fmt::Result {
      match serde_json::to_string(&self.0) {
         Ok(text) => f.write_str(&text),
         Err(_) => Err(std::fmt::Error),
      }
   }
}

impl MessageBody {
   fn suppress_notifications(&mut self) {
      let flags = self
         .0
         .get("flags")
         .and_then(|flags| flags.as_u64())
         .unwrap_or(0);
      self.0.insert(
         "flags".to_owned(),
         Json::from(flags | SUPPRESS_NOTIFICATIONS),
      );
   }
}

struct SilentMessageToggle;

impl Plugin for SilentMessageToggle {
   async fn init() -> Result<(), String> {
      settings::define(&[
         Spec {
            key:         "always".to_owned(),
            title:       "Send every message silently".to_owned(),
            description: Some("Nobody gets a notification or a sound, like @silent".to_owned()),
            kind:        Kind::Switch(false),
         },
         Spec {
            key:         "prefix".to_owned(),
            title:       "Silent prefix".to_owned(),
            description: Some(
               "A message starting with this goes out silently, without the prefix. Empty turns \
                it off"
                  .to_owned(),
            ),
            kind:        Kind::Text("!s ".to_owned()),
         },
      ]);
      let hook = intercept_requests(0, &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/messages".to_owned()),
         contains: None,
      });
      let send = hook_send(0);
      HOOKS.set(vec![hook]);
      SEND.set(Some(send));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> messages_handler::Verdict {
      let toggle = Toggle::new();
      let Some(rest) = toggle.strip_prefix(&text) else {
         return messages_handler::Verdict::Keep;
      };
      messages_handler::Verdict::Replace(rest)
   }

   fn discord_request(_tag: u32, request: Request) -> discord_write_handler::RequestVerdict {
      let toggle = Toggle::new();
      if !toggle.silent() {
         return discord_write_handler::RequestVerdict::Keep;
      }
      let Some(body) = request.body else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let Ok(json) = serde_json::from_str::<Json>(&body) else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let Json::Object(map) = json else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let mut json = MessageBody(map);
      json.suppress_notifications();
      discord_write_handler::RequestVerdict::Body(json.to_string())
   }
}
