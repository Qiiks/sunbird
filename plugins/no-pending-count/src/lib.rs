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

#[derive(Clone, Copy)]
enum Switch {
   FriendRequests,
   MessageRequests,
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
   const ALL: [Switch; 2] = [Self::FriendRequests, Self::MessageRequests];

   const fn index(self) -> usize {
      self as usize
   }

   const fn key(self) -> &'static str {
      match self {
         Self::FriendRequests => "friendRequests",
         Self::MessageRequests => "messageRequests",
      }
   }

   const fn title(self) -> &'static str {
      match self {
         Self::FriendRequests => "Hide friend requests count",
         Self::MessageRequests => "Hide message requests count",
      }
   }

   const fn description(self) -> &'static str {
      match self {
         Self::FriendRequests => "On the Home button, the Friends row and the inbox's Friends tab",
         Self::MessageRequests => {
            "On the Message Requests row, which still shows while there are requests"
         },
      }
   }

   const fn tweak(self) -> Tweak {
      match self {
         Self::FriendRequests => Tweak::HideFriendRequestCount,
         Self::MessageRequests => Tweak::HideMessageRequestCount,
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
                     &format!("hiding counts needs Desktop Phoenix: {}", err),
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

struct NoPendingCount;

impl Plugin for NoPendingCount {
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
