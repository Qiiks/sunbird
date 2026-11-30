use std::cell::RefCell;

use sunbird::plugin::{
   log::{
      Level,
      write,
   },
   tweaks::{
      Held,
      hide,
   },
};

#[derive(sunbird_sdk::Settings)]
struct Options {
   #[setting(
      key = "gift",
      title = "Hide Gift button",
      description = "Remove the Nitro Gift button from the chat composer",
      default = true
   )]
   gift:  bool,
   #[setting(
      key = "voice",
      title = "Hide Voice Message button",
      description = "Remove the Record Voice Message button from the chat composer",
      default = false
   )]
   voice: bool,
}

/// A hidden button, held while its switch is on.
struct Hold(Option<Held>);

impl Hold {
   fn set(&mut self, on: bool, id: &'static str) {
      if !on {
         self.0 = None;
         return;
      }
      if self.0.is_some() {
         return;
      }
      match hide(id) {
         Ok(held) => self.0 = Some(held),
         Err(err) => write(Level::Warn, &format!("{}: {}", id, err.name())),
      }
   }
}

struct Composer {
   gift:  Hold,
   voice: Hold,
}

impl Composer {
   fn sync(&mut self, options: &Options) {
      self.gift.set(options.gift, "composer.gift");
      self.voice.set(options.voice, "Record Voice Message");
   }
}

thread_local! {
   static COMPOSER: RefCell<Composer> = const {
      RefCell::new(Composer {
         gift:  Hold(None),
         voice: Hold(None),
      })
   };
}

struct HideComposerButtons;

#[sunbird_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Hides extra buttons in the message bar (Gift, Voice Message, etc.)",
   version: "1.1.0",
   author: "mantikafasi",
)]
impl Plugin for HideComposerButtons {
   async fn init() -> Result<(), String> {
      COMPOSER.with_borrow_mut(|composer| composer.sync(&Options::load()));
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      COMPOSER.with_borrow_mut(|composer| composer.sync(&options));
   }
}
