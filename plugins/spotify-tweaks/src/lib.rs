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

struct Switch {
   key:         &'static str,
   title:       &'static str,
   description: &'static str,
   tweak:       Tweak,
}

const SWITCHES: [Switch; 2] = [
   Switch {
      key:         "keepPlayingInVoice",
      title:       "No auto-pause",
      description: "Keep Spotify playing after 30 seconds of talking in voice",
      tweak:       Tweak::SpotifyKeepPlayingInVoice,
   },
   Switch {
      key:         "keepActivityWhenIdle",
      title:       "Keep activity while idle",
      description: "Keep showing what you listen to when you go idle",
      tweak:       Tweak::SpotifyKeepActivityWhenIdle,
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
                     &format!(
                        "{} is unavailable on this build of Phoenix: {err:?}",
                        SWITCHES[index].key
                     ),
                  )
               },
            }
         },
         (false, true) => held[index] = None,
         (true, true) | (false, false) => {},
      }
   });
}

struct SpotifyTweaks;

impl Plugin for SpotifyTweaks {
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
