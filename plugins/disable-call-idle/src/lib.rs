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
      key = "dmCall",
      title = "Stay in DM calls alone",
      description = "Discord leaves a DM call after 3 minutes with nobody else in it",
      default = true
   )]
   dm_call:   bool,
   #[setting(
      key = "guildAfk",
      title = "Skip the server AFK timeout",
      description = "Discord moves idle members to the AFK channel or disconnects them",
      default = true
   )]
   guild_afk: bool,
}

/// A tweak, held while its switch is on.
struct Hold(Option<Held>);

impl Hold {
   fn set(&mut self, on: bool, tweak: Tweak) {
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
               &format!("call idle timers need Desktop Phoenix: {}", err.name()),
            )
         },
      }
   }
}

struct Timers {
   dm_call:   Hold,
   guild_afk: Hold,
}

impl Timers {
   fn sync(&mut self, options: &Options) {
      self.dm_call.set(options.dm_call, Tweak::KeepDmCalls);
      self.guild_afk.set(options.guild_afk, Tweak::NoAfkMove);
   }
}

thread_local! {
   static TIMERS: RefCell<Timers> = const {
      RefCell::new(Timers {
         dm_call:   Hold(None),
         guild_afk: Hold(None),
      })
   };
}

struct DisableCallIdle;

#[sunbird_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Stops Discord from leaving a DM call after 3 minutes alone and from moving or disconnecting idle members for server AFK (Desktop)",
   version: "0.2.0",
   author: "catboysense",
)]
impl Plugin for DisableCallIdle {
   async fn init() -> Result<(), String> {
      TIMERS.with_borrow_mut(|timers| timers.sync(&Options::load()));
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      TIMERS.with_borrow_mut(|timers| timers.sync(&options));
   }
}
