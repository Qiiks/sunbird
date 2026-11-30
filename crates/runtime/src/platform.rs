//! What a platform crate gives the core: its HTTP stack, its view of
//! Phoenix's cache, its share of the `phoenix` API and its way of telling the
//! user things. `phoenix-runtime-mobile` and `phoenix-runtime-desktop`
//! implement it and pass it to [`crate::start`].

use std::{
   ffi::c_void,
   path::Path,
};

use phoenix_hook::image::Image;
use rquickjs::{
   Ctx,
   Object,
};

use crate::{
   discord::{
      Authorization,
      DiscordError,
   },
   fetch::{
      FetchError,
      Request,
      Response,
   },
   permissions::Permissions,
   remote,
   store::{
      Rows,
      StoreError,
   },
   update::{
      Slot,
      Update,
   },
};

/// Where a wasm plugin's button goes.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum MountSlot {
   ComposerActions,
   HeaderActions,
   ServerList,
}

#[derive(Clone, Debug)]
pub enum IconSpec {
   /// A Mana icon by its name in the running build.
   Mana(String),
   Svg(String),
   Url(String),
}

/// A wasm plugin's button, as the platform draws it.
#[derive(Clone, Debug)]
pub struct ButtonSpec {
   pub label:    String,
   pub icon:     Option<IconSpec>,
   /// Drawn in the accent tint, like a toggle that is on.
   pub active:   bool,
   pub disabled: bool,
}

/// Why the platform could not do what a wasm plugin asked.
#[derive(Clone, Copy, Debug)]
pub enum UiRefusal {
   NotOnThisPlatform,
   NotFoundInThisBuild,
   Failed,
}

/// A switch that stays on while any plugin holds it.
#[derive(Clone, Copy, Debug)]
pub enum Tweak {
   HideFriendRequestCount,
   HideMessageRequestCount,
   KeepDmCalls,
   NoAfkMove,
   SaveAvatars,
   CollapseChannels,
   StayAfterForward,
   NoHaptics,
   SpotifyKeepPlayingInVoice,
   SpotifyKeepActivityWhenIdle,
}

/// Where a wasm plugin's decorator draws, and what an item's id names.
#[derive(Clone, Copy, Debug, PartialEq, Eq)]
pub enum Decoration {
   /// Under a message's content, by message id.
   MessageContent,
   /// After a message's timestamp, by message id.
   MessageHeader,
   /// After a name in the member and DM lists, by user id.
   MemberName,
   /// After the author's name in message headers, by user id.
   AuthorName,
   /// Before a channel's name, by channel id.
   ChannelStart,
   /// At a channel row's end, by channel id.
   ChannelEnd,
   /// A row of a server's tooltip, by server id.
   ServerTooltip,
}

/// An icon a decoration draws, filled with `color` (32-bit ARGB). Phones show
/// `uri` as it is.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Glyph {
   /// SVG sources, one unless it animates.
   pub frames:   Vec<String>,
   pub frame_ms: u32,
   pub color:    Option<u32>,
   pub uri:      Option<String>,
}

/// What one wasm decorator drew for one item. Colors are 32-bit ARGB.
#[derive(Clone, Debug, PartialEq, Eq)]
pub struct Rendered {
   pub priority: i32,
   pub text:     String,
   pub color:    Option<u32>,
   pub tint:     Option<u32>,
   pub icons:    Vec<Glyph>,
}

/// A wasm plugin's decorator, as platforms see it.
#[derive(Clone, Debug)]
pub struct WasmDecorator {
   pub id:         u64,
   pub plugin:     String,
   pub decoration: Decoration,
   pub priority:   i32,
}

/// A row in a menu or a picker.
#[derive(Clone, Debug)]
pub struct ChoiceSpec {
   pub label:  String,
   pub icon:   Option<IconSpec>,
   pub danger: bool,
}

/// A wasm plugin's row in the message long-press menu.
#[derive(Clone, Debug)]
pub struct WasmAction {
   pub id:          u64,
   pub plugin:      String,
   pub row:         ChoiceSpec,
   pub priority:    i32,
   /// Shown only where [`crate::wasm_action_visible`] says so.
   pub conditional: bool,
   /// A submenu on Desktop.
   pub children:    Vec<ChoiceSpec>,
}

/// A hold a platform handed out, which it takes back by the same value.
#[derive(Clone, Copy, Debug)]
pub enum Holding {
   Tweak(u64),
   Hidden(u64),
}

/// What the user has open.
#[derive(Clone, Debug, Default)]
pub struct Here {
   pub channel: Option<String>,
   pub guild:   Option<String>,
   pub me:      Option<String>,
}

/// Something the user should hear about outside the settings page.
pub enum Notice<'a> {
   /// The site has a newer loader or newer plugins.
   UpdateAvailable(&'a Update),
   /// Plugins updated in place.
   PluginsUpdated(&'a [String]),
}

pub trait Platform: Sync {
   /// Sends `request` through the platform's own HTTP stack.
   fn send(&self, request: &Request) -> Result<Response, FetchError>;

   /// Runs `sql` with `args` bound to its `?`s over the cache at `database`.
   fn query(&self, database: &Path, sql: &str, args: &[String]) -> Result<Rows, StoreError>;

   /// Sends `method path` with Phoenix's session headers and waits for the
   /// answer.
   fn discord(
      &self,
      method: &str,
      path: &str,
      headers: Vec<(String, String)>,
      body: Vec<u8>,
   ) -> Result<Response, DiscordError>;

   /// Opens Phoenix's `OAuth2` authorize flow and returns the redirect URL.
   fn authorize(&self, request: &Authorization) -> Result<String, DiscordError>;

   /// Runs libdiscord's command `request` (`{"type": name, ...args}`) and
   /// returns its JSON reply, on clients that have the command layer.
   fn command(&self, _name: &str, _request: &str) -> Result<String, DiscordError> {
      Err(DiscordError::NoCommands)
   }

   /// Keeps the platform's own JS state in `ctx`'s userdata.
   fn init(&self, ctx: &Ctx<'_>) -> rquickjs::Result<()>;

   /// Adds the platform's namespaces to a plugin's `phoenix` object, the
   /// ones `permissions` grants.
   fn api<'js>(
      &self,
      ctx: &Ctx<'js>,
      plugin: &str,
      permissions: &Permissions,
      api: &Object<'js>,
      messages: &Object<'js>,
   ) -> rquickjs::Result<()>;

   /// Adds what only the console prompt's `phoenix` object gets.
   fn console<'js>(&self, _ctx: &Ctx<'js>, _phoenix: &Object<'js>) -> rquickjs::Result<()> {
      Ok(())
   }

   /// Drops what `plugin` registered with the platform.
   fn unload(&self, ctx: &Ctx<'_>, plugin: &str);

   /// Starts the staff unlock against `image`.
   fn staff(&self, image: &'static Image<'static>);

   /// Runs first in every gateway handler call, with the store it received.
   fn gateway(&self, store: *mut c_void);

   /// A plugin hook changed the text of a message from `original` to `shown`.
   fn rewritten(&self, _original: String, _shown: String) {}

   /// Runs before the plugins load, with phoenix's home directory.
   fn before_plugins(&self, _home: &Path) {}

   /// Runs once the plugins loaded. `first_run` is true when the user had no
   /// saved choices yet.
   fn started(&self, first_run: bool, plugins: &[String]);

   /// Redraws the settings pages, after what they show changed.
   fn refresh(&self);

   /// A line was logged by the module `target`.
   fn logged(&self, _target: &str) {}

   fn toast(&self, message: &str);

   fn notify(&self, notice: Notice<'_>);

   /// Whether the site's loader updates this install, so site plugins wait
   /// for it.
   fn updates_loader(&self) -> bool {
      false
   }

   /// How the user gets a newer loader when [`Self::updates_loader`] is false.
   fn loader_update_hint(&self) -> &'static str {
      "restart Sunbird to update"
   }

   /// Installs the site's loader `version`, with `update`'s plugins, and
   /// releases `slot` when done.
   fn update_loader(&self, _slot: Slot, _version: &str, _update: &Update) {}

   /// Answers a debug shell request the core does not know.
   fn route(&self, _request: &remote::Request) -> Option<remote::Reply> {
      None
   }

   /// The endpoints [`Self::route`] answers, for the debug shell's help.
   fn routes(&self) -> &'static str {
      ""
   }

   /// Adds or replaces the wasm button `id` in `slot`. A press reaches
   /// [`crate::wasm::pressed`].
   fn mount_button(
      &self,
      _plugin: &str,
      _slot: MountSlot,
      _id: u64,
      _button: &ButtonSpec,
   ) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   /// Redraws the mounted wasm button `id` in place.
   fn update_button(&self, _id: u64, _button: &ButtonSpec) {}

   fn unmount(&self, _id: u64) {}

   fn here(&self) -> Here {
      Here::default()
   }

   fn insert_composer(&self, _text: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn copy(&self, _text: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn open_url(&self, _url: &str) -> Result<(), UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   /// Holds `tweak` for plugin `plugin`.
   fn take(&self, _plugin: &str, _tweak: Tweak) -> Result<Holding, UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   /// Hides the views with accessibility id `id` for plugin `plugin`.
   fn hide(&self, _plugin: &str, _id: &str) -> Result<Holding, UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn let_go(&self, _holding: Holding) {}

   /// Shows a picker of `options`, or with `message` a dialog, and waits for
   /// the index picked, `None` when dismissed. Blocks, so call it off
   /// Discord's UI threads.
   fn choose(
      &self,
      _title: Option<&str>,
      _message: Option<&str>,
      _options: &[ChoiceSpec],
   ) -> Result<Option<u32>, UiRefusal> {
      Err(UiRefusal::NotOnThisPlatform)
   }

   fn action_added(&self, _action: &WasmAction) {}

   fn action_removed(&self, _action: &WasmAction) {}

   fn decorator_added(&self, _decorator: &WasmDecorator) {}

   fn decorator_removed(&self, _decorator: &WasmDecorator) {}

   /// Forgets what `decorator` drew for item `id`, or for every item, and
   /// asks it again.
   fn redecorate(&self, _decorator: &WasmDecorator, _id: Option<u64>) {}
}
