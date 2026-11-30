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
   plugin: SpotifyTweaks,
   grants: [],
   description: "Keeps Spotify playing while you talk in voice and keeps its activity while you are idle",
   version: "0.2.0",
   author: "spikers",
}

#[derive(Clone, Copy)]
enum Switch {
   KeepPlayingInVoice,
   KeepActivityWhenIdle,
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
   const ALL: [Switch; 2] = [Self::KeepPlayingInVoice, Self::KeepActivityWhenIdle];

   const fn index(self) -> usize {
      self as usize
   }

   const fn key(self) -> &'static str {
      match self {
         Self::KeepPlayingInVoice => "keepPlayingInVoice",
         Self::KeepActivityWhenIdle => "keepActivityWhenIdle",
      }
   }

   const fn title(self) -> &'static str {
      match self {
         Self::KeepPlayingInVoice => "No auto-pause",
         Self::KeepActivityWhenIdle => "Keep activity while idle",
      }
   }

   const fn description(self) -> &'static str {
      match self {
         Self::KeepPlayingInVoice => "Keep Spotify playing after 30 seconds of talking in voice",
         Self::KeepActivityWhenIdle => "Keep showing what you listen to when you go idle",
      }
   }

   const fn tweak(self) -> Tweak {
      match self {
         Self::KeepPlayingInVoice => Tweak::SpotifyKeepPlayingInVoice,
         Self::KeepActivityWhenIdle => Tweak::SpotifyKeepActivityWhenIdle,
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
                     &format!(
                        "{} is unavailable on this build of Phoenix: {}",
                        switch.key(),
                        err
                     ),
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

struct SpotifyTweaks;

impl Plugin for SpotifyTweaks {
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
