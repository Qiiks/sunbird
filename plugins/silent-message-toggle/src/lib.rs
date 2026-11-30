use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::{
   discord_write_handler,
   messages_handler,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   entities::Body,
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

   fn discord_request(
      _tag: u32,
      _request: Request,
      body: &Body,
   ) -> discord_write_handler::RequestVerdict {
      let toggle = Toggle::new();
      if !toggle.silent() {
         return discord_write_handler::RequestVerdict::Keep;
      }
      for message in body.messages() {
         let _ = message.set_flags(message.flags() | SUPPRESS_NOTIFICATIONS);
      }
      discord_write_handler::RequestVerdict::Keep
   }
}
