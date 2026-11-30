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
      Tweak,
      take,
   },
};

sunbird_sdk::plugin! {
   plugin: DisableCallIdle,
   grants: [],
   description: "Stops Discord from leaving a DM call after 3 minutes alone and from moving or disconnecting idle members for server AFK (Desktop)",
   version: "0.2.0",
   author: "catboysense",
}

#[derive(Clone, Copy)]
enum Switch {
   DmCall,
   GuildAfk,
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
   const ALL: [Switch; 2] = [Self::DmCall, Self::GuildAfk];

   const fn index(self) -> usize {
      self as usize
   }

   const fn key(self) -> &'static str {
      match self {
         Self::DmCall => "dmCall",
         Self::GuildAfk => "guildAfk",
      }
   }

   const fn title(self) -> &'static str {
      match self {
         Self::DmCall => "Stay in DM calls alone",
         Self::GuildAfk => "Skip the server AFK timeout",
      }
   }

   const fn description(self) -> &'static str {
      match self {
         Self::DmCall => "Discord leaves a DM call after 3 minutes with nobody else in it",
         Self::GuildAfk => "Discord moves idle members to the AFK channel or disconnects them",
      }
   }

   const fn tweak(self) -> Tweak {
      match self {
         Self::DmCall => Tweak::KeepDmCalls,
         Self::GuildAfk => Tweak::NoAfkMove,
      }
   }

   fn spec(self) -> Spec {
      Spec {
         key:         self.key().to_owned(),
         title:       self.title().to_owned(),
         description: Some(self.description().to_owned()),
         kind:        Kind::Switch(true),
      }
   }

   fn hold(self) -> Result<Held, &'static str> {
      take(self.tweak()).map_err(|err| err.name())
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
               Err(err) => {
                  write(
                     Level::Warn,
                     &format!("call idle timers need Desktop Phoenix: {}", err),
                  )
               },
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

struct DisableCallIdle;

impl Plugin for DisableCallIdle {
   async fn init() -> Result<(), String> {
      settings::define(
         &Switch::ALL
            .iter()
            .map(|switch| switch.spec())
            .collect::<Vec<_>>(),
      );
      STATE.with_borrow_mut(|state| {
         for switch in Switch::ALL {
            let on = !matches!(settings::get(switch.key()), Value::Switch(false));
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
