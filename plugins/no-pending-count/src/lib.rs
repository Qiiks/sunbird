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
   plugin: NoPendingCount,
   grants: [],
   description: "Hides the badge counts of incoming friend requests and message requests (Desktop)",
   version: "0.2.0",
   author: "0Allu",
}

struct Switch {
   key:         &'static str,
   title:       &'static str,
   description: &'static str,
   tweak:       Tweak,
}

const SWITCHES: [Switch; 2] = [
   Switch {
      key:         "friendRequests",
      title:       "Hide friend requests count",
      description: "On the Home button, the Friends row and the inbox's Friends tab",
      tweak:       Tweak::HideFriendRequestCount,
   },
   Switch {
      key:         "messageRequests",
      title:       "Hide message requests count",
      description: "On the Message Requests row, which still shows while there are requests",
      tweak:       Tweak::HideMessageRequestCount,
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
                     &format!("hiding counts needs Desktop Phoenix: {err:?}"),
                  )
               },
            }
         },
         (false, true) => held[index] = None,
         (true, true) | (false, false) => {},
      }
   });
}

struct NoPendingCount;

impl Plugin for NoPendingCount {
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
