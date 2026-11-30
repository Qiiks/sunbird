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
      key = "friendRequests",
      title = "Hide friend requests count",
      description = "On the Home button, the Friends row and the inbox's Friends tab",
      default = true
   )]
   friend_requests:  bool,
   #[setting(
      key = "messageRequests",
      title = "Hide message requests count",
      description = "On the Message Requests row, which still shows while there are requests",
      default = true
   )]
   message_requests: bool,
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
               &format!("hiding counts needs Desktop Phoenix: {}", err.name()),
            );
         },
      }
   }
}

struct Hidden {
   friend_requests:  Hold,
   message_requests: Hold,
}

impl Hidden {
   fn sync(&mut self, options: &Options) {
      self
         .friend_requests
         .set(options.friend_requests, Tweak::HideFriendRequestCount);
      self
         .message_requests
         .set(options.message_requests, Tweak::HideMessageRequestCount);
   }
}

thread_local! {
   static HIDDEN: RefCell<Hidden> = const {
      RefCell::new(Hidden {
         friend_requests:  Hold(None),
         message_requests: Hold(None),
      })
   };
}

struct NoPendingCount;

#[sunbird_sdk::plugin(
   settings: Options,
   grants: [],
   description: "Hides the badge counts of incoming friend requests and message requests (Desktop)",
   version: "0.2.0",
   author: "0Allu",
)]
impl Plugin for NoPendingCount {
   async fn init() -> Result<(), String> {
      HIDDEN.with_borrow_mut(|hidden| hidden.sync(&Options::load()));
      Ok(())
   }

   async fn setting_changed(_key: OptionsKey, options: Options) {
      HIDDEN.with_borrow_mut(|hidden| hidden.sync(&options));
   }
}
