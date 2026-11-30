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

struct Switch {
   key:         &'static str,
   title:       &'static str,
   description: &'static str,
   tweak:       Tweak,
}

const SWITCHES: [Switch; 2] = [
   Switch {
      key:         "dmCall",
      title:       "Stay in DM calls alone",
      description: "Discord leaves a DM call after 3 minutes with nobody else in it",
      tweak:       Tweak::KeepDmCalls,
   },
   Switch {
      key:         "guildAfk",
      title:       "Skip the server AFK timeout",
      description: "Discord moves idle members to the AFK channel or disconnects them",
      tweak:       Tweak::NoAfkMove,
   },
];

thread_local! {
   static HELD: RefCell<[Option<Held>; 2]> = const { RefCell::new([None, None]) };
}

fn sync(index: usize, on: bool) {
   HELD.with_borrow_mut(|held| {
      match (on, held[index].is_some()) {
         (true, false) => {
            match take(SWITCHES[index].tweak) {
               Ok(hold) => held[index] = Some(hold),
               Err(err) => {
                  write(
                     Level::Warn,
                     &format!("call idle timers need Desktop Phoenix: {err:?}"),
                  )
               },
            }
         },
         (false, true) => held[index] = None,
         (true, true) | (false, false) => {},
      }
   });
}

struct DisableCallIdle;

impl Plugin for DisableCallIdle {
   async fn init() -> Result<(), String> {
      settings::define(
         &SWITCHES
            .iter()
            .map(|switch| {
               Spec {
                  key:         switch.key.to_owned(),
                  title:       switch.title.to_owned(),
                  description: Some(switch.description.to_owned()),
                  kind:        Kind::Switch(true),
               }
            })
            .collect::<Vec<_>>(),
      );
      for (index, switch) in SWITCHES.iter().enumerate() {
         sync(
            index,
            !matches!(settings::get(switch.key), Value::Switch(false)),
         );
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
