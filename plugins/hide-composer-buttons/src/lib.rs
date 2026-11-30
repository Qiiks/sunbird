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

#[derive(Clone, Copy)]
enum Switch {
   Gift,
   Voice,
}

impl std::str::FromStr for Switch {
   type Err = ();

   fn from_str(key: &str) -> Result<Self, Self::Err> {
      Self::ALL
         .into_iter()
         .find(|switch| switch.key() == key)
         .ok_or(())
   }
}

impl Switch {
   const ALL: [Switch; 2] = [Self::Gift, Self::Voice];

   const fn index(self) -> usize {
      self as usize
   }

   const fn key(self) -> &'static str {
      match self {
         Self::Gift => "gift",
         Self::Voice => "voice",
      }
   }

   const fn title(self) -> &'static str {
      match self {
         Self::Gift => "Hide Gift button",
         Self::Voice => "Hide Voice Message button",
      }
   }

   const fn description(self) -> &'static str {
      match self {
         Self::Gift => "Remove the Nitro Gift button from the chat composer",
         Self::Voice => "Remove the Record Voice Message button from the chat composer",
      }
   }

   const fn default(self) -> bool {
      match self {
         Self::Gift => true,
         Self::Voice => false,
      }
   }

   const fn id(self) -> &'static str {
      match self {
         Self::Gift => "composer.gift",
         Self::Voice => "Record Voice Message",
      }
   }

   fn spec(self) -> Spec {
      Spec {
         key:         self.key().to_owned(),
         title:       self.title().to_owned(),
         description: Some(self.description().to_owned()),
         kind:        Kind::Switch(self.default()),
      }
   }

   fn hold(self) -> Result<Held, &'static str> {
      hide(self.id()).map_err(|err| err.name())
   }
}

#[derive(Default)]
struct State {
   held: [Option<Held>; 2],
}

impl State {
   fn sync(&mut self, switch: Switch, on: bool) {
      let held = &mut self.held[switch.index()];
      match (on, held.is_some()) {
         (true, false) => {
            match switch.hold() {
               Ok(hold) => *held = Some(hold),
               Err(err) => write(Level::Warn, &format!("{}: {}", switch.id(), err)),
            }
         },
         (false, true) => *held = None,
         (true, true) | (false, false) => {},
      }
   }
}

thread_local! {
   static STATE: RefCell<State> = const { RefCell::new(State { held: [const { None }; 2] }) };
}

struct HideComposerButtons;

impl Plugin for HideComposerButtons {
   async fn init() -> Result<(), String> {
      settings::define(
         &Switch::ALL
            .iter()
            .map(|switch| switch.spec())
            .collect::<Vec<_>>(),
      );
      STATE.with_borrow_mut(|state| {
         for switch in Switch::ALL {
            let on = match settings::get(switch.key()) {
               Value::Switch(on) => on,
               Value::Text(_) | Value::Number(_) | Value::None => switch.default(),
            };
            state.sync(switch, on);
         }
      });
      Ok(())
   }

   async fn setting_changed(key: String, value: Value) {
      if let (Ok(switch), Value::Switch(on)) = (key.parse(), value) {
         STATE.with_borrow_mut(|state| state.sync(switch, on));
      }
   }
}
