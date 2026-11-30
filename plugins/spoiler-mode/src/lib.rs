use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::{
   discord_write_handler,
   messages_handler,
   ui_handler,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Route,
   },
   discord_write::intercept_requests,
   host::running_on,
   log::{
      Level,
      write,
   },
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
   storage,
   types::{
      Icon,
      Place,
      Platform,
   },
   ui::{
      Button,
      ButtonStyle,
      Component,
      Mounted,
      Node,
      Slot,
      mount,
      toast,
   },
};

sunbird_sdk::plugin! {
   plugin: SpoilerMode,
   grants: [discord_write, messages],
   description: "Adds a toggle to automatically spoiler everything you send",
   version: "1.4.0",
   author: "cmdr-chara",
}

const KEY: &str = "enabled";
const LIMIT: usize = 2000;
const EYE: &str = concat!(
   "M12 4.5C6.9 4.5 3 7.9 1.3 11.3a1.6 1.6 0 0 0 0 1.4C3 16.1 6.9 19.5 12 19.5s9-3.4 10.7-6.8a1.6 \
    1.6 0 0 0 0-1.4C21 7.9 17.1 4.5 12 4.5Z",
   "M12 16.5a4.5 4.5 0 1 1 0-9 4.5 4.5 0 0 1 0 9Z",
   "M12 14.5a2.5 2.5 0 1 0 0-5 2.5 2.5 0 0 0 0 5Z",
);

fn glyph(path: &str, struck: bool) -> String {
   let (open, line) = if struck {
      (
         r##"<defs><mask id="cut"><rect width="24" height="24" fill="#fff"/><path d="M3 3 21 21" stroke="#000" stroke-width="5" stroke-linecap="round"/></mask></defs><g mask="url(#cut)">"##,
         r##"<path d="M3 3 21 21" stroke="#000" stroke-width="2" stroke-linecap="round"/>"##,
      )
   } else {
      ("<g>", "")
   };
   format!(
      r##"<svg xmlns="http://www.w3.org/2000/svg" viewBox="0 0 24 24"><g>{open}<path fill="#000" fill-rule="evenodd" d="{path}"/></g>{line}</g></svg>"##
   )
}

fn desktop() -> bool {
   matches!(
      running_on(),
      Platform::Windows | Platform::Linux | Platform::Macos
   )
}

fn icon(on: bool) -> Icon {
   if desktop() {
      Icon::Svg(glyph(EYE, !on))
   } else {
      Icon::Mana("ic_mana_image_spoiler".to_owned())
   }
}

fn look(on: bool) -> Component {
   let label = if on {
      "Spoiler mode (on)"
   } else {
      "Spoiler mode (off)"
   };
   Component::Button(Button {
      label:    label.to_owned(),
      icon:     Some(icon(on)),
      style:    ButtonStyle::Icon,
      active:   on,
      disabled: false,
   })
}

struct Toggle {
   node:     Node,
   _mounted: Mounted,
}

struct Hooks {
   _send:        SendHook,
   _interceptor: Interceptor,
}

thread_local! {
   static ON: Cell<bool> = const { Cell::new(false) };
   static BUTTON: RefCell<Option<Toggle>> = const { RefCell::new(None) };
   static HOOKS: RefCell<Option<Hooks>> = const { RefCell::new(None) };
}

fn set(on: bool) {
   ON.set(on);
   if let Err(err) = storage::set(KEY, if on { "true" } else { "false" }) {
      write(Level::Warn, &format!("saving {KEY}: {err:?}"));
   }
   BUTTON.with_borrow(|button| {
      if let Some(button) = button {
         let _ = button.node.update(&look(on));
      }
   });
}

fn wrap_text(text: &str) -> Option<String> {
   if text.trim().is_empty() || text.contains("||") {
      return None;
   }
   if text.len() + 4 > LIMIT {
      toast("Message too long to wrap in spoilers");
      return None;
   }
   Some(format!("||{text}||"))
}

struct SpoilerMode;

impl Plugin for SpoilerMode {
   async fn init() -> Result<(), String> {
      let saved = storage::get(KEY)
         .and_then(|json| serde_json::from_str::<bool>(&json).ok())
         .unwrap_or(false);
      settings::define(&[Spec {
         key:         KEY.to_owned(),
         title:       "Spoiler mode".to_owned(),
         description: Some(
            "Wrap outgoing messages and attachments in spoilers automatically".to_owned(),
         ),
         kind:        Kind::Switch(saved),
      }]);
      let on = match settings::get(KEY) {
         Value::Switch(on) => on,
         _ => saved,
      };
      ON.set(on);

      let node = Node::create(0, &look(on)).map_err(|err| format!("{err:?}"))?;
      match mount(Slot::ComposerActions, &node) {
         Ok(mounted) => {
            BUTTON.set(Some(Toggle {
               node,
               _mounted: mounted,
            }));
         },
         Err(err) => write(Level::Info, &format!("no composer button: {err:?}")),
      }

      HOOKS.set(Some(Hooks {
         _send:        hook_send(0),
         _interceptor: intercept_requests(0, &Route {
            method:   Some(Method::Post),
            prefix:   Some("/channels/".to_owned()),
            suffix:   Some("/messages".to_owned()),
            contains: None,
         }),
      }));
      Ok(())
   }

   fn send(_tag: u32, text: String, _place: Place) -> messages_handler::Verdict {
      if !ON.get() {
         return messages_handler::Verdict::Keep;
      }
      match wrap_text(&text) {
         Some(wrapped) => messages_handler::Verdict::Replace(wrapped),
         None => messages_handler::Verdict::Keep,
      }
   }

   fn discord_request(_tag: u32, request: Request) -> discord_write_handler::RequestVerdict {
      if !ON.get() {
         return discord_write_handler::RequestVerdict::Keep;
      }
      let Some(body) = request.body.as_deref() else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let Ok(mut payload) = serde_json::from_str::<serde_json::Value>(body) else {
         return discord_write_handler::RequestVerdict::Keep;
      };
      let mut changed = false;
      if let Some(content) = payload.get("content").and_then(|content| content.as_str()) {
         if let Some(wrapped) = wrap_text(content) {
            payload["content"] = serde_json::Value::String(wrapped);
            changed = true;
         }
      }
      if let Some(attachments) = payload
         .get_mut("attachments")
         .and_then(|attachments| attachments.as_array_mut())
      {
         for attachment in attachments.iter_mut() {
            if let Some(filename) = attachment
               .get("filename")
               .and_then(|filename| filename.as_str())
            {
               if !filename.starts_with("SPOILER_") {
                  attachment["filename"] = serde_json::Value::String(format!("SPOILER_{filename}"));
                  changed = true;
               }
            }
         }
      }
      if changed {
         discord_write_handler::RequestVerdict::Body(payload.to_string())
      } else {
         discord_write_handler::RequestVerdict::Keep
      }
   }

   async fn setting_changed(key: String, value: Value) {
      if let (KEY, Value::Switch(on)) = (key.as_str(), value) {
         set(on);
      }
   }

   async fn ui_event(_tag: u32, event: ui_handler::Event, _place: Place) {
      if let ui_handler::Event::Press = event {
         set(!ON.get());
      }
   }
}
