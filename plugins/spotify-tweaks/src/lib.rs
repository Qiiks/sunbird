use std::cell::RefCell;

use sunbird::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      Tweak,
      take,
   },
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "keepPlayingInVoice",
      title = "No auto-pause",
      description = "Keep Spotify playing after 30 seconds of talking in voice",
      default = true
   )]
   keep_playing_in_voice:   bool,
   #[setting(
      key = "keepActivityWhenIdle",
      title = "Keep activity while idle",
      description = "Keep showing what you listen to when you go idle",
      default = true
   )]
   keep_activity_when_idle: bool,
}

/// A tweak, held while its switch is on.
struct Hold(Option<Held>);

impl Hold {
   fn set(&mut self, on: bool, tweak: Tweak, key: &'static str) {
      if !on {
         self.0 = None;
         return;
      }
      if self.0.is_some() {
         return;
      }
      match take(tweak) {
         Ok(held) => self.0 = Some(held),
         Err(err) => {
            write(
               Level::Warn,
               &format!(
                  "{} is unavailable on this build of Phoenix: {}",
                  key,
                  err.name()
               ),
            )
         },
      }
   }
}

struct Tweaks {
   keep_playing_in_voice:   Hold,
   keep_activity_when_idle: Hold,
}

impl Tweaks {
   fn sync(&mut self, options: &Options) {
      self.keep_playing_in_voice.set(
         options.keep_playing_in_voice,
         Tweak::SpotifyKeepPlayingInVoice,
         "keepPlayingInVoice",
      );
      self.keep_activity_when_idle.set(
         options.keep_activity_when_idle,
         Tweak::SpotifyKeepActivityWhenIdle,
         "keepActivityWhenIdle",
      );
   }
}

thread_local! {
   static TWEAKS: RefCell<Tweaks> = const {
      RefCell::new(Tweaks {
         keep_playing_in_voice:   Hold(None),
         keep_activity_when_idle: Hold(None),
      })
   };
}

struct SpotifyTweaks;

#[sunbird_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Keeps Spotify playing while you talk in voice and keeps its activity while you are idle",
   version: "0.2.0",
   author: "spikers",
)]
impl Plugin for SpotifyTweaks {
   async fn init() -> Result<(), String> {
      TWEAKS.with_borrow_mut(|tweaks| tweaks.sync(&Options::load()));
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      TWEAKS.with_borrow_mut(|tweaks| tweaks.sync(&options));
   }
}
