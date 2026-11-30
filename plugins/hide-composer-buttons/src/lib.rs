use std::cell::RefCell;

use sunbird::plugin::{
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
   tweaks::{
      Held,
      hide,
   },
};

sunbird_sdk::plugin! {
   plugin: HideComposerButtons,
   grants: [],
   description: "Hides extra buttons in the message bar (Gift, Voice Message, etc.)",
   version: "1.1.0",
   author: "mantikafasi",
}

struct Switch {
   key:         &'static str,
   title:       &'static str,
   description: &'static str,
   id:          &'static str,
   default:     bool,
}

const SWITCHES: [Switch; 2] = [
   Switch {
      key:         "gift",
      title:       "Hide Gift button",
      description: "Remove the Nitro Gift button from the chat composer",
      id:          "composer.gift",
      default:     true,
   },
   Switch {
      key:         "voice",
      title:       "Hide Voice Message button",
      description: "Remove the Record Voice Message button from the chat composer",
      id:          "Record Voice Message",
      default:     false,
   },
];

thread_local! {
   static HELD: RefCell<[Option<Held>; 2]> = const { RefCell::new([None, None]) };
}

fn sync(index: usize, on: bool) {
   HELD.with_borrow_mut(|held| {
      match (on, held[index].is_some()) {
         (true, false) => {
            match hide(SWITCHES[index].id) {
               Ok(hold) => held[index] = Some(hold),
               Err(err) => write(Level::Warn, &format!("{}: {err:?}", SWITCHES[index].id)),
            }
         },
         (false, true) => held[index] = None,
         (true, true) | (false, false) => {},
      }
   });
}

struct HideComposerButtons;

impl Plugin for HideComposerButtons {
   async fn init() -> Result<(), String> {
      settings::define(
         &SWITCHES
            .iter()
            .map(|switch| {
               Spec {
                  key:         switch.key.to_owned(),
                  title:       switch.title.to_owned(),
                  description: Some(switch.description.to_owned()),
                  kind:        Kind::Switch(switch.default),
               }
            })
            .collect::<Vec<_>>(),
      );
      for (index, switch) in SWITCHES.iter().enumerate() {
         let on = match settings::get(switch.key) {
            Value::Switch(on) => on,
            Value::Text(_) | Value::Number(_) | Value::None => switch.default,
         };
         sync(index, on);
      }
      Ok(())
   }

   async fn setting_changed(key: String, value: Value) {
      if let (Some(index), Value::Switch(on)) =
         (SWITCHES.iter().position(|switch| switch.key == key), value)
      {
         sync(index, on);
      }
   }
}
