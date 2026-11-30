use std::cell::{
   Cell,
   RefCell,
};

use exports::sunbird::plugin::{
   commands_handler,
   discord_handler,
   discord_write_handler,
   lifecycle,
   settings_handler,
   ui_handler,
};
use sunbird::plugin::{
   discord::{
      Interceptor,
      Method,
      Request,
      Response,
      Route,
   },
   discord_write::intercept_requests,
   host::running_on,
   log::{
      Level,
      write,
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
   },
};

sunbird_sdk::plugin! {
   grants: [discord_write],
   description: "Prevents Discord from sending typing indicators",
   version: "1.2.0",
   author: "mantikafasi",
}

const KEY: &str = "enabled";

// A filled glyph filling the chat bar's 20px box, a little past Mana's 16px
// since an outline reads lighter, or the same struck through with a gap cut
// around the line, as Discord draws its off states.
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

// Five keys, four keys offset under them, then the space bar.
const KEYBOARD: &str = concat!(
   "M3.5 4.5h17a2.5 2.5 0 0 1 2.5 2.5v10a2.5 2.5 0 0 1-2.5 2.5h-17A2.5 2.5 0 0 1 1 17V7a2.5 2.5 ",
   "0 0 1 2.5-2.5Z",
   "M4 7.5h2v2H4Z M7.5 7.5h2v2h-2Z M11 7.5h2v2h-2Z M14.5 7.5h2v2h-2Z M18 7.5h2v2h-2Z",
   "M5.75 11h2v2h-2Z M9.25 11h2v2h-2Z M12.75 11h2v2h-2Z M16.25 11h2v2h-2Z",
   "M7 14.5h10v2H7Z",
);

/// The composer button while it is drawn. Struck through while typing is
/// hidden, the way others see it.
fn look(on: bool) -> Component {
   Component::Button(Button {
      label:    if on { "Silent typing (on)" } else { "Silent typing (off)" }.to_owned(),
      icon:     Some(Icon::Svg(glyph(KEYBOARD, on))),
      style:    ButtonStyle::Icon,
      active:   on,
      disabled: false,
   })
}

/// The composer button and the mount that keeps it drawn.
struct Toggle {
   node:     Node,
   _mounted: Mounted,
}

thread_local! {
   static ON: Cell<bool> = const { Cell::new(true) };
   static BUTTON: RefCell<Option<Toggle>> = const { RefCell::new(None) };
   static TYPING: RefCell<Option<Interceptor>> = const { RefCell::new(None) };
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

struct SilentTyping;

impl lifecycle::Guest for SilentTyping {
   async fn init() -> Result<(), String> {
      let saved = storage::get(KEY).is_none_or(|json| json != "false");
      settings::define(&[Spec {
         key:         KEY.to_owned(),
         title:       "Silent typing".to_owned(),
         description: Some("Keep others from seeing that you are typing".to_owned()),
         kind:        Kind::Switch(saved),
      }]);
      let on = match settings::get(KEY) {
         Value::Switch(on) => on,
         Value::Text(_) | Value::Number(_) | Value::None => saved,
      };
      ON.set(on);

      // Phones have no Mana keyboard icon, so they keep the setting only.
      if matches!(running_on(), Platform::Windows | Platform::Linux | Platform::Macos) {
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
      }

      TYPING.set(Some(intercept_requests(0, &Route {
         method:   Some(Method::Post),
         prefix:   Some("/channels/".to_owned()),
         suffix:   Some("/typing".to_owned()),
         contains: None,
      })));
      Ok(())
   }
}

impl discord_write_handler::Guest for SilentTyping {
   fn on_request(_tag: u32, _request: Request) -> discord_write_handler::RequestVerdict {
      if ON.get() {
         discord_write_handler::RequestVerdict::Drop
      } else {
         discord_write_handler::RequestVerdict::Keep
      }
   }

   async fn on_response(_tag: u32, _request: Request, _response: Response) -> Option<Response> {
      None
   }
}

impl discord_handler::Guest for SilentTyping {
   async fn on_response(_tag: u32, _request: Request, _response: Response) {}
}

impl settings_handler::Guest for SilentTyping {
   async fn on_change(key: String, value: Value) {
      if let (KEY, Value::Switch(on)) = (key.as_str(), value) {
         set(on);
      }
   }

   async fn on_press(_key: String) {}
}

impl ui_handler::Guest for SilentTyping {
   async fn on_event(_tag: u32, event: ui_handler::Event, _place: Place) {
      if let ui_handler::Event::Press = event {
         set(!ON.get());
      }
   }

   fn render(_tag: u32, _item: ui_handler::Item) -> Option<Node> {
      None
   }

   fn render_row(_tag: u32, _index: u32) -> Node {
      unreachable!("silent-typing makes no lists")
   }
}

impl commands_handler::Guest for SilentTyping {
   async fn run(_tag: u32, _args: String, _place: Place) -> commands_handler::Outcome {
      commands_handler::Outcome::None
   }
}

export!(SilentTyping);
